use super::*;

#[test]
fn no_implicit_binding_or_partial_body() {
    let a = resource("A", "v1");
    let mut log = history(&[&a, &a]);
    let plain = Facts::collect(&log, &registry(), &[]).unwrap();
    assert!(plain.observations.is_empty());
    assert_eq!(
        plain
            .plan(&selection(), &model(8000), &[])
            .unwrap()
            .messages,
        plain.messages
    );
    let mut wrong = a.clone();
    wrong.object = "B".into();
    assert_eq!(
        summarize_args(&read(a.clone()).input),
        summarize_args(&read(wrong.clone()).input)
    );
    observe(&mut log, &a, body(&wrong));
    observe(
        &mut log,
        &a,
        crate::tokenizer::truncate_to_tokens(body(&a), 30),
    );
    observe(&mut log, &a, json!({"error":{"message":"unknown"}}));
    let bound = Facts::collect(&log, &registry(), &[read(a.clone()), read(wrong)]).unwrap();
    assert_eq!(bound.results.len(), 5);
    assert_eq!(bound.observations.len(), 2);
    let plan = bound.plan(&selection(), &model(8000), &[]).unwrap();
    assert_eq!(plan.receipts.len(), 1);
    assert_eq!(plan.messages[4..], bound.messages[4..]);
    let mut fake = read(a.clone());
    fake.resource.scope = "wrong".into();
    assert!(matches!(
        Facts::collect(&log, &registry(), &[read(a), fake]),
        Err(Gap::Conflict)
    ));
}

#[test]
fn pinned_versions_and_revocation() {
    let old = resource("A", "v2");
    let new = resource("A", "v3");
    let later = resource("A", "v4");
    let mut other = old.clone();
    other.scope = "ws2".into();
    let mut partial = old.clone();
    partial.range = "1..5".into();
    let log = history(&[&old, &new, &old, &other, &partial]);
    let mut reads = [old.clone(), new.clone(), other.clone(), partial.clone()].map(read);
    let facts = Facts::collect(&log, &registry(), &reads).unwrap();
    let mut s = selection();
    s.required.extend([old.clone(), new.clone()]);
    let m = model(8000);
    let plan = facts.plan(&s, &m, &[]).unwrap();
    assert_eq!(plan.receipts.len(), 1);
    assert_eq!(plan.receipts[&Slot(5, 0)], Slot(1, 0));
    reads.reverse();
    assert_eq!(
        plan,
        Facts::collect(&log, &registry(), &reads)
            .unwrap()
            .plan(&s, &m, &[])
            .unwrap()
    );
    assert_eq!(facts.plan(&s, &model(400), &[]), Err(Gap::Capacity));
    s.require_current.insert(new.clone());
    assert_eq!(facts.plan(&s, &m, &[]), Err(Gap::Unavailable));
    s.current.insert(new);
    assert!(facts.plan(&s, &m, &[]).is_ok());
    s.required.insert(later);
    assert_eq!(facts.plan(&s, &m, &[]), Err(Gap::Unavailable));
    s.denied.insert(Slot(1, 0));
    assert_eq!(facts.plan(&s, &m, &[]), Err(Gap::Forbidden));
    assert_eq!(
        facts.plan(&Selection::default(), &m, &[]),
        Err(Gap::Forbidden)
    );
}

#[test]
fn mixed_parallel_group_keeps_decision_and_write() {
    let r = resource("A", "1");
    let mut log = history(&[&r]);
    let input = read(r.clone()).input;
    let msg = vec![
        ContentBlock::Text("keep API".into()),
        ContentBlock::ToolUse {
            id: "write".into(),
            name: "write".into(),
            input: json!({}),
        },
        ContentBlock::ToolUse {
            id: "read".into(),
            name: "read".into(),
            input: input.clone(),
        },
    ];
    log.append(Event::AssistantMessage {
        content: msg.clone(),
    });
    for (name, args) in [("write", json!({})), ("read", input)] {
        log.append(Event::ToolDispatched {
            tool_use_id: name.into(),
            tool_name: name.into(),
            args_summary: summarize_args(&args),
        });
    }
    assert!(matches!(
        Facts::collect(&log, &registry(), &[]),
        Err(Gap::Protocol)
    ));
    log.append(Event::ToolResult {
        tool_use_id: "write".into(),
        content: json!({"changed":true}),
    });
    log.append(Event::ToolResult {
        tool_use_id: "read".into(),
        content: body(&r),
    });
    let facts = Facts::collect(&log, &registry(), &[read(r)]).unwrap();
    let p = facts.plan(&selection(), &model(8000), &[]).unwrap();
    assert_eq!(p.messages[2].content, msg);
    assert_eq!(p.messages[3].content[0], facts.messages[3].content[0]);
    assert_eq!(p.receipts[&Slot(3, 1)], Slot(1, 0));
    assert_eq!(facts.results[&Slot(3, 1)].call_block, 2);
    let mut bad = p.messages.clone();
    bad.insert(
        3,
        Message {
            role: Role::User,
            content: vec![ContentBlock::Text("insert".into())],
        },
    );
    assert_eq!(p.validate(&facts, &bad), Err(Gap::Protocol));
}

#[test]
fn coding_versions_share_bodies_and_evidence_expires() {
    let a = resource("A", "w1");
    let b = resource("A", "w2");
    let dep = resource("B", "w2");
    let mut log = history(&[&a, &a, &a, &a, &b, &b, &b, &b]);
    log.append(Event::UserMessage {
        content: vec![ContentBlock::Text(
            "keep API, compare both versions, no commit".into(),
        )],
    });
    let facts = Facts::collect(&log, &registry(), &[read(a.clone()), read(b.clone())]).unwrap();
    let mut s = selection();
    s.required.extend([a, b.clone()]);
    s.current.extend([b.clone(), dep.clone()]);
    s.evidence.push(Evidence {
        slot: Slot(9, 0),
        depends_on: vec![b, dep.clone()],
        valid_until: 20,
    });
    let p = measure("coding", &facts, &s);
    assert!(p.stale.is_empty());
    assert_eq!(p.receipts.len(), 6);
    assert_eq!(21000 - p.receipts.len() * 2000, 9000);
    s.current.remove(&dep);
    let changed = facts.plan(&s, &model(12000), &[]).unwrap();
    assert!(changed.stale.contains(&Slot(9, 0)));
    assert_eq!(changed.receipts[&Slot(13, 0)], Slot(11, 0));
    assert_eq!(changed.messages[9], facts.messages[9]);
}

#[test]
fn calendar_partial_update_never_replaces_the_week_or_promotes_mail() {
    let week = resource("busy/week", "1");
    let tue = resource("busy/tuesday", "2");
    let mut log = log_with_source();
    log.append(Event::UserMessage {
        content: vec![ContentBlock::Text("no invitations".into())],
    });
    for mail in ["meet at X", "send now"] {
        observe(&mut log, &resource("mail", mail), json!(mail));
    }
    for _ in 0..3 {
        observe(&mut log, &week, body(&week));
    }
    observe(&mut log, &tue, body(&tue));
    log.append(Event::UserMessage {
        content: vec![ContentBlock::Text("afternoon only".into())],
    });
    let facts =
        Facts::collect(&log, &registry(), &[read(week.clone()), read(tue.clone())]).unwrap();
    let mut s = selection();
    s.current.insert(tue.clone());
    s.invalid_ranges
        .insert(week.clone(), ["Tuesday".to_owned()].into());
    s.required.extend([week, tue.clone()]);
    s.evidence.push(Evidence {
        slot: Slot(12, 0),
        depends_on: vec![tue],
        valid_until: 10,
    });
    let p = measure("calendar", &facts, &s);
    assert_eq!(p.receipts.len(), 2);
    let ContentBlock::ToolResult { content, .. } = &p.messages[6].content[0] else {
        panic!()
    };
    assert_eq!(content["no_longer_current"], json!(["Tuesday"]));
    assert_eq!(content["historical_result"]["text"], " record".repeat(768));
    assert_eq!(15500 - p.receipts.len() * 3000, 9500);
    assert_eq!(p.messages[..5], facts.messages[..5]);
    assert_eq!(p.messages[12..], facts.messages[12..]);
    assert_eq!(facts.inputs.len(), 2);
    assert!(p.stale.is_empty());
    s.now = 10;
    assert!(facts
        .plan(&s, &model(12000), &[])
        .unwrap()
        .stale
        .contains(&Slot(12, 0)));
}

#[test]
fn implementation_domain_and_policy_are_required_on_replay() {
    let a = resource("A", "v1");
    let log = history(&[&a, &a]);
    for field in ["implementation", "scope", "policy", "unidentified"] {
        let mut entry = read(a.clone());
        let mut desc = description();
        match field {
            "implementation" => desc.tools = Some([("read".into(), Some("v2".into()))].into()),
            "scope" => desc.authorization_domain = Some("other".into()),
            "policy" => desc.policy_revision = Some("p2".into()),
            _ => desc.tools = None,
        }
        entry.source = desc.fingerprint();
        let facts = Facts::collect(&log, &registry(), &[entry]).unwrap();
        assert!(facts.observations.is_empty(), "{field}");
        assert!(facts
            .plan(&selection(), &model(4000), &[])
            .unwrap()
            .receipts
            .is_empty());
    }
}

// Compaction can retain old blocks verbatim. They cannot acquire the identity
// of a later observation even when the provider reuses the same call ID.
#[test]
fn compaction_clears_bindings_even_when_a_call_id_is_reused() {
    let r = resource("A", "v1");
    let mut log = history(&[&r, &r]);
    let mut copied = log.messages()[..2].to_vec();
    let next_id = format!("c{}", log.events().len() + 1);
    if let ContentBlock::ToolUse { id, .. } = &mut copied[0].content[0] {
        id.clone_from(&next_id);
    }
    if let ContentBlock::ToolResult { tool_use_id, .. } = &mut copied[1].content[0] {
        tool_use_id.clone_from(&next_id);
    }
    log.append(Event::Compacted { messages: copied });
    observe(&mut log, &r, body(&r));
    let facts = Facts::collect(&log, &registry(), &[read(r)]).unwrap();
    assert_eq!(
        facts.results.keys().copied().collect::<Vec<_>>(),
        vec![Slot(3, 0)]
    );
    assert!(facts.observations.is_empty());
    assert!(facts
        .plan(&selection(), &model(4000), &[])
        .unwrap()
        .receipts
        .is_empty());
}

#[test]
fn optional_timeout_cannot_hide_required_capacity_or_pin_loss() {
    let old = resource("A", "v1");
    let current = resource("A", "v2");
    let b = resource("B", "v1");
    let log = history(&[&old, &b, &old, &current]);
    let reads = [old.clone(), current.clone(), b.clone()].map(read);
    let f = Facts::collect(&log, &registry(), &reads).unwrap();
    let mut s = selection();
    s.current.insert(current.clone());
    s.require_current.insert(current.clone());
    s.optional_timeouts.insert(resource("C", "v1"));
    s.superseded.insert(old.clone(), current);
    assert_eq!(f.plan(&s, &model(400), &[]), Err(Gap::Capacity));
    let p = f.plan(&s, &model(5000), &[]).unwrap();
    assert_eq!(p.optional_timeouts, 1);
    assert_eq!(p.retired, [Slot(1, 0), Slot(5, 0)].into());
    assert_eq!(p.messages[3], f.messages[3]);
    assert_eq!(p.messages[7], f.messages[7]);
    assert!(p.receipts.is_empty());
    s.required.insert(old.clone());
    let pinned = f.plan(&s, &model(5000), &[]).unwrap();
    assert!(pinned.retired.is_empty());
    assert_eq!(pinned.messages[1], f.messages[1]);
    assert_eq!(pinned.receipts[&Slot(5, 0)], Slot(1, 0));
    s.superseded.insert(old, b);
    assert_eq!(f.plan(&s, &model(5000), &[]), Err(Gap::Conflict));
}

fn measure(name: &str, facts: &Facts, s: &Selection) -> RequestPlan {
    let m = model(12000);
    let expected = facts.plan(s, &m, &[]).unwrap();
    let mut samples = [0; 11];
    let mut baseline = [0; 11];
    for (prep, old) in samples.iter_mut().zip(&mut baseline) {
        let t = std::time::Instant::now();
        let budget = ContextBudget::estimate(&m, &facts.messages, &[]).unwrap();
        *old = t.elapsed().as_micros();
        assert!(budget.fits());
        let t = std::time::Instant::now();
        let plan = facts.plan(s, &m, &[]).unwrap();
        *prep = t.elapsed().as_micros();
        assert_eq!(plan, expected);
    }
    samples.sort_unstable();
    baseline.sort_unstable();
    eprintln!(
        "{name} messages={} -> {} prepare_us={} -> {}",
        crate::run::context_budget::tokens(&facts.messages),
        crate::run::context_budget::tokens(&expected.messages),
        baseline[5],
        samples[5]
    );
    expected
}

#[test]
fn repeated_ids_in_separate_groups_cannot_anchor_receipts() {
    let r = resource("A", "v1");
    let mut log = history(&[&r]);
    let group = log.events()[1..].to_vec();
    for e in group {
        log.append(e.kind);
    }
    let facts = Facts::collect(&log, &registry(), &[read(r)]).unwrap();
    assert_eq!(facts.results.len(), 2);
    assert!(facts.observations.is_empty());
    assert_eq!(
        facts
            .plan(&selection(), &model(6000), &[])
            .unwrap()
            .messages,
        facts.messages
    );
}

#[test]
fn partial_invalidation_reaches_dependent_evidence_only() {
    let week = resource("calendar", "v0");
    let mut day = resource("calendar", "v1");
    day.range = "Thu".into();
    let log = history(&[&week, &day]);
    let facts =
        Facts::collect(&log, &registry(), &[read(week.clone()), read(day.clone())]).unwrap();
    let mut s = selection();
    s.current.extend([week.clone(), day.clone()]);
    s.invalid_ranges.insert(week.clone(), ["Tue".into()].into());
    for (i, dependency) in [week.clone(), day.clone()].into_iter().enumerate() {
        s.evidence.push(Evidence {
            slot: Slot(i * 2 + 1, 0),
            depends_on: vec![dependency],
            valid_until: 10,
        });
    }
    s.require_current.insert(day.clone());
    let p = facts.plan(&s, &model(8000), &[]).unwrap();
    assert_eq!(p.stale, [Slot(1, 0)].into());
    s.invalid_ranges.clear();
    s.now = 10;
    assert_eq!(facts.plan(&s, &model(8000), &[]), Err(Gap::Unavailable));
    s.require_current.clear();
    s.required.insert(day);
    assert_eq!(facts.plan(&s, &model(8000), &[]).unwrap().stale.len(), 2);
}
