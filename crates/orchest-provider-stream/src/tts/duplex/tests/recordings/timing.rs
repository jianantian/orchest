use super::{Frame, FIRST, LAST, MORE};
use serde_json::Value;

#[derive(Default)]
struct Timeline {
    text: String,
    end_ms: f64,
    bytes: usize,
}

impl Timeline {
    fn add(&mut self, word: &Value, aliyun: bool) {
        let (text, begin, end, unit) = if aliyun {
            ("text", "begin_time", "end_time", 1.0)
        } else {
            ("word", "startTime", "endTime", 1000.0)
        };
        let start = word[begin].as_f64().unwrap() * unit;
        let end = word[end].as_f64().unwrap() * unit;
        assert!(
            start >= self.end_ms && end >= start,
            "invalid span {start}..{end} after {}",
            self.end_ms
        );
        self.end_ms = end;
        self.text.push_str(word[text].as_str().unwrap());
    }

    fn verify(&self, expected: &str) {
        assert_eq!(self.text, expected, "timed text mismatch");
        assert!(
            self.end_ms > 0.0 && self.end_ms <= self.bytes as f64 / 48.0,
            "timestamps outside 24 kHz mono PCM16"
        );
    }
}

pub(super) fn check(frames: &[Frame]) {
    let mut timelines: [Timeline; 3] = Default::default();
    let mut count = 0;
    for frame in frames {
        match frame {
            f if f.starts_context() => count += 1,
            Frame::Pcm(n) => {
                assert!(*n > 0 && n % 2 == 0);
                timelines[count - 1].bytes += n;
            }
            Frame::Aliyun(v)
                if v.pointer("/payload/output/type").and_then(Value::as_str)
                    == Some("sentence-end") =>
            {
                for word in v["payload"]["output"]["sentence"]["words"]
                    .as_array()
                    .unwrap()
                {
                    timelines[count - 1].add(word, true);
                }
            }
            Frame::Volcengine(364, v) => {
                let t = &mut timelines[count - 1];
                let offset = t.text.len();
                for word in v["words"].as_array().unwrap() {
                    t.add(word, false);
                }
                assert_eq!(&t.text[offset..], v["text"].as_str().unwrap());
            }
            _ => {}
        }
    }
    assert_eq!(count, 3);
    timelines[0].verify(&format!("{FIRST}{MORE}"));
    timelines[2].verify(LAST);
}

#[test]
#[should_panic(expected = "invalid span")]
fn rejects_regressing_word() {
    let mut timeline = Timeline::default();
    let word = serde_json::json!({"text":"春","begin_time":0,"end_time":150});
    timeline.add(&word, true);
    timeline.add(&word, true);
}

#[test]
#[should_panic(expected = "outside")]
fn rejects_span_beyond_pcm() {
    let mut timeline = Timeline {
        bytes: 4800,
        ..Default::default()
    };
    timeline.add(
        &serde_json::json!({"word":"春","startTime":0,"endTime":0.2}),
        false,
    );
    timeline.verify("春");
}

#[test]
#[should_panic(expected = "timed text mismatch")]
fn rejects_wrong_content_even_when_timestamps_fit() {
    let mut timeline = Timeline {
        bytes: 9600,
        ..Default::default()
    };
    timeline.add(
        &serde_json::json!({"word":"春","startTime":0,"endTime":0.1}),
        false,
    );
    timeline.verify("春天");
}
