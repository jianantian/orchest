use orchest_provider_stream::fixture::{FixtureInput, FixtureLine};

// Both files are mandatory for each provider already captured. New recordings
// are also discovered before their dialect is added to this list.
const RECORDED: &[&str] = &["aliyun", "volcengine", "deepgram", "elevenlabs"];

pub(super) fn fixtures(dialect: &str) -> Vec<String> {
    let mut files = vec![format!("{dialect}/hello.jsonl")];
    let recorded = format!("{dialect}/recorded.jsonl");
    if RECORDED.contains(&dialect)
        || std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/asr")
            .join(&recorded)
            .exists()
    {
        files.push(recorded);
    }
    if let Ok(candidate) = std::env::var("ORCHEST_ASR_CANDIDATE") {
        assert!(candidate.starts_with(".candidate-") && !candidate.contains('/'));
        files.push(format!("{dialect}/{candidate}"));
    }
    files
}

pub(super) fn validate_recording(dialect: &str, lines: &[FixtureLine]) {
    use orchest_provider_stream::fixture::redact;
    let Some(FixtureLine::Meta(meta)) = lines.first() else {
        panic!("missing recording metadata")
    };
    assert_eq!(meta["source"], "recorded");
    assert_eq!(meta["dialect"], dialect);
    assert!(meta["model"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(
        meta["pcm_sha256"],
        include_str!("../fixtures/asr/standard.sha256").trim(),
        "wrong PCM digest"
    );
    assert_eq!(meta["finalize_at_ms"], 1300);
    assert!(
        meta.get("finalize_receipt").is_none(),
        "recorded happy path must not exempt receipt errors"
    );
    let mut bytes = 0;
    let mut finalized = false;
    let mut ended = false;
    for line in &lines[1..] {
        match line {
            FixtureLine::Meta(_) => panic!("extra metadata or unrecorded frame"),
            FixtureLine::Input(input) => {
                assert!(!ended);
                match input {
                    FixtureInput::Audio { bytes: n } => {
                        assert!(*n > 0 && n % 2 == 0);
                        bytes += n;
                    }
                    FixtureInput::Finalize => {
                        assert!(!finalized);
                        assert_eq!(bytes, 1300 * 32);
                        finalized = true;
                    }
                    FixtureInput::End => ended = true,
                }
            }
            FixtureLine::Send(_) => {}
            FixtureLine::Recv(_) | FixtureLine::RecvOpenspeech(_) => {
                let raw = serde_json::to_value(line).unwrap();
                let mut clean = raw.clone();
                redact(&mut clean);
                assert!(raw == clean, "unredacted frame");
            }
        }
    }
    assert!(finalized && ended, "missing Finalize or end");
    assert_eq!(bytes, 6500 * 32);
}

pub(super) fn words(text: &str) -> String {
    text.split(|ch: char| {
        ch.is_whitespace() || ch.is_ascii_punctuation() || "，。？！（）".contains(ch)
    })
    .filter(|word| !word.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchest_provider_stream::fixture::parse_fixture;

    #[test]
    fn formatting_does_not_mask_dropped_or_reordered_words() {
        assert_eq!(words(" Hello,   WORLD. "), "hello world");
        assert_ne!(words("Hello."), "hello world");
        assert_ne!(words("World, hello"), "hello world");
    }

    #[test]
    #[should_panic(expected = "wrong PCM digest")]
    fn rejects_different_audio() {
        let mut lines =
            parse_fixture(include_str!("../fixtures/asr/aliyun/recorded.jsonl")).unwrap();
        if let FixtureLine::Meta(meta) = &mut lines[0] {
            meta["pcm_sha256"] = "different".into();
        }
        validate_recording("aliyun", &lines);
    }

    #[test]
    #[should_panic(expected = "unredacted frame")]
    fn rejects_identifier_leak() {
        let mut lines =
            parse_fixture(include_str!("../fixtures/asr/aliyun/recorded.jsonl")).unwrap();
        lines.push(FixtureLine::Recv(
            serde_json::json!({"header":{"task_uuid":"private"}}),
        ));
        validate_recording("aliyun", &lines);
    }

    #[test]
    #[should_panic(expected = "missing Finalize or end")]
    fn rejects_truncation() {
        let mut lines =
            parse_fixture(include_str!("../fixtures/asr/aliyun/recorded.jsonl")).unwrap();
        lines.retain(|line| !matches!(line, FixtureLine::Input(FixtureInput::End)));
        validate_recording("aliyun", &lines);
    }
}
