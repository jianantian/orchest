//! Host fixture only. One authoritative final statement per admitted call,
//! one accounting scope, integer units. SDK token events never enter this sum.
use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Admission {
    task: u8,
    call: u8,
    owner: ModelAttempt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Statement {
    id: u8,
    call: u8,
    units: u64,
}

// Recompute from an authorized snapshot. Identical receipts can be redelivered.
// Conflicts, orphan receipts or multiple final statements require host review.
fn reconcile(
    admissions: &[Admission],
    statements: &[Statement],
) -> Option<HashMap<u8, Option<u64>>> {
    let mut receipts = HashMap::new();
    let mut prices = HashMap::new();
    for a in admissions {
        if prices.insert(a.call, None).is_some() {
            return None;
        }
    }
    for s in statements {
        if let Some(old) = receipts.insert(s.id, s) {
            if old != s {
                return None;
            }
            continue;
        }
        if prices.get_mut(&s.call)?.replace(s.units).is_some() {
            return None;
        }
    }
    Some(prices)
}

#[tokio::test]
async fn only_the_admitted_attempt_can_claim_a_call() {
    // A needs rework. B has no accepted delivery. Its charges still count.
    let original = run(Behavior::Unconfirmed).await[0];
    let retry = run(Behavior::Retry).await;
    let cancelled = run(Behavior::Pending).await[0];
    let duplicate = run(Behavior::Refuse).await[0];
    let admitted = [
        Admission {
            task: 1,
            call: 10,
            owner: original,
        },
        Admission {
            task: 1,
            call: 11,
            owner: retry[0],
        },
        Admission {
            task: 1,
            call: 12,
            owner: retry[1],
        },
        Admission {
            task: 2,
            call: 13,
            owner: cancelled,
        },
    ];
    let mut ambiguous = admitted.to_vec();
    ambiguous.push(Admission {
        owner: duplicate,
        ..admitted[2]
    });
    assert!(reconcile(&ambiguous, &[]).is_none());
    let returned = Statement {
        id: 1,
        call: 12,
        units: 20,
    };
    let late = Statement {
        id: 2,
        call: 10,
        units: 7,
    };
    let failed = Statement {
        id: 3,
        call: 11,
        units: 0,
    };
    let mut receipts = vec![returned, returned];
    let first = reconcile(&admitted, &receipts).unwrap();
    assert_eq!(first.values().flatten().sum::<u64>(), 20);
    assert_eq!(first.values().filter(|v| v.is_none()).count(), 3);

    // Rebuilding the adapter can propose the same call ID in a new SDK run.
    // Joining by candidate call alone would incorrectly attach the previous bill.
    let claim = |task, call, attempt| {
        admitted
            .iter()
            .find(|a| a.task == task && a.call == call && a.owner == attempt)
            .map(|a| first[&a.call])
    };
    assert_eq!(claim(1, 12, retry[1]), Some(Some(20)));
    assert_eq!(claim(1, 12, duplicate), None);
    assert_eq!(claim(2, 12, retry[1]), None);
    assert_eq!(claim(2, 13, cancelled), Some(None));

    receipts.extend([failed, late]);
    let next = reconcile(&admitted, &receipts).unwrap();
    assert_eq!(next[&11], Some(0));
    assert_eq!(next[&13], None);
    let known = next.values().flatten().sum::<u64>();
    assert_eq!(known, 27);
    assert_eq!(first[&10], None);
    // Acceptance comes from host review, independent of the successful retry.
    // Keep the exact ratio without rounding.
    let per_delivery = |accepted: usize| (accepted > 0).then_some((known, accepted));
    assert_eq!(per_delivery(0), None);
    assert_eq!(per_delivery(1), Some((27, 1)));
    receipts.push(Statement {
        id: 4,
        call: 13,
        units: 5,
    });
    let final_prices = reconcile(&admitted, &receipts).unwrap();
    assert_eq!(final_prices.values().flatten().sum::<u64>(), 32);
    for invalid in [
        Statement {
            units: 21,
            ..returned
        },
        Statement { id: 5, ..returned },
        Statement {
            id: 6,
            call: 99,
            units: 1,
        },
    ] {
        let mut conflicting = receipts.clone();
        conflicting.push(invalid);
        assert!(reconcile(&admitted, &conflicting).is_none());
    }
}
