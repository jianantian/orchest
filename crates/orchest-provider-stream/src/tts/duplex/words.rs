//! Normalize the verified native token formats without synthesizing timing data.
use orchest_protocol::{ErrorCode, ProtocolError, TtsWord};
use serde_json::Value;

pub(in crate::tts) enum Format {
    CosyVoice,
    Seed,
    MiniMax,
}

#[allow(clippy::result_large_err)] // justified: shared protocol error
pub(in crate::tts) fn parse(raw: &Value, format: Format) -> Result<Vec<TtsWord>, ProtocolError> {
    let (text, start, end, scale) = match format {
        Format::CosyVoice => ("text", "begin_time", "end_time", 1.0),
        Format::Seed => ("word", "startTime", "endTime", 1000.0),
        Format::MiniMax => ("word", "time_begin", "time_end", 1.0),
    };
    let invalid = || super::stream_error("invalid TTS word timestamps");
    let mut words = Vec::new();
    let mut previous = 0.0;
    for token in raw.as_array().ok_or_else(invalid)? {
        let start_ms = token[start].as_f64().ok_or_else(invalid)? * scale;
        let end_ms = token[end].as_f64().ok_or_else(invalid)? * scale;
        if !end_ms.is_finite() || start_ms < previous || end_ms < start_ms {
            return Err(invalid());
        }
        words.push(TtsWord {
            text: token[text].as_str().ok_or_else(invalid)?.into(),
            start_ms,
            end_ms,
        });
        previous = end_ms;
    }
    Ok(words)
}

#[allow(clippy::result_large_err)] // justified: shared protocol error
pub(in crate::tts) fn enable(
    options: &mut Value,
    key: &str,
    value: Value,
) -> Result<(), ProtocolError> {
    if options.get(key).is_some_and(|v| v != &value) {
        return Err(ProtocolError::new(
            ErrorCode::UnsupportedOption,
            format!("{key} conflicts with required word timestamps"),
        ));
    }
    options[key] = value;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_fractional_milliseconds_and_rejects_invalid_intervals() {
        let seed = json!([{"word":"Hi","startTime":0.00025,"endTime":0.0125}]);
        let parsed = parse(&seed, Format::Seed).unwrap();
        assert_eq!((parsed[0].start_ms, parsed[0].end_ms), (0.25, 12.5));
        for bad in [
            json!(null),
            json!([{"word":"Hi","time_begin":0}]),
            json!([{"word":"Hi","time_begin":-1,"time_end":0}]),
            json!([{"word":"Hi","time_begin":3,"time_end":2}]),
            json!([{"word":"Hi","time_begin":1,"time_end":3},{"word":"!","time_begin":0,"time_end":1}]),
        ] {
            assert!(parse(&bad, Format::MiniMax).is_err());
        }
    }
}
