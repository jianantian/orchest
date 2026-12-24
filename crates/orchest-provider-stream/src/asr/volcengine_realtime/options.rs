use super::{invalid, AudioFormat, ProtocolError, StreamingTranscribeRequest, CATALOG_EXT, MODEL};
use serde_json::{json, Value};

pub(super) struct Config {
    pub payload: Value,
    pub vad: bool,
    pub pcm: Option<(u64, u64)>,
}

#[allow(clippy::result_large_err)] // justified: shared protocol error
pub(super) fn prepare(mut request: StreamingTranscribeRequest) -> Result<Config, ProtocolError> {
    let required = CATALOG_EXT.take_required_capabilities(&mut request.options)?;
    let needs = |name: &str| required.iter().any(|s| s == name);
    let o = &request.options;
    let format = match request.format {
        AudioFormat::Pcm | AudioFormat::Pcm16Le => "pcm",
        AudioFormat::Wav | AudioFormat::WavPcm16Le => "wav",
        AudioFormat::Mp3 => "mp3",
        AudioFormat::Ogg | AudioFormat::OggOpus => "ogg",
        _ => return Err(invalid("expected pcm, wav, mp3 or ogg")),
    };
    if !o.is_object() && !o.is_null() {
        return Err(invalid("expected ASR options object"));
    }
    if ["model", "model_name"]
        .iter()
        .any(|k| o.get(k).is_some_and(|v| v != MODEL))
    {
        return Err(invalid("conflicting ASR model"));
    }
    let rate = o
        .get("sample_rate")
        .map_or(Some(16000), Value::as_u64)
        .filter(|r| (1..=u64::from(u32::MAX)).contains(r))
        .ok_or_else(|| invalid("expected positive sample_rate"))?;
    let delay = o
        .get("delay")
        .map_or(Some("high"), Value::as_str)
        .filter(|s| matches!(*s, "low" | "medium" | "high"))
        .ok_or_else(|| invalid("invalid transcription delay"))?;
    let mut transcription = json!({"model":MODEL,"delay":delay});
    if let Some(words) = o.get("keywords") {
        if !words
            .as_array()
            .is_some_and(|v| v.iter().all(Value::is_string))
        {
            return Err(invalid("expected keywords string array"));
        }
        transcription["keywords"] = words.clone();
    }
    let require_vad = needs("server_endpointing") || needs("speech_started");
    let turn = o.get("turn_detection").cloned().unwrap_or_else(|| {
        if require_vad {
            json!({"type":"server_vad"})
        } else {
            Value::Null
        }
    });
    let vad = !turn.is_null();
    if (vad && needs("client_finalize")) || (!vad && require_vad) {
        return Err(invalid("conflicting turn_detection capabilities"));
    }
    if vad
        && (turn["type"] != "server_vad"
            || turn
                .get("silence_duration_ms")
                .is_some_and(|v| !v.as_u64().is_some_and(|n| (100..=5000).contains(&n)))
            || turn
                .get("initial_forced_speech_duration_ms")
                .is_some_and(|v| !v.is_u64()))
    {
        return Err(invalid("invalid server_vad configuration"));
    }
    let mut ext = o.get("extension").cloned().unwrap_or_else(|| json!({}));
    if !ext.is_object() {
        return Err(invalid("expected extension object"));
    }
    if ext.get("request").is_none() {
        ext["request"] = json!({})
    }
    let r = &mut ext["request"];
    if !r.is_object() {
        return Err(invalid("expected extension.request object"));
    }
    for (cap, flag) in [
        ("words", "show_words_timestamps"),
        ("speaker", "enable_speaker_info"),
    ] {
        if needs(cap) {
            if r.get(flag).is_some_and(|v| v != true) {
                return Err(invalid("required ASR capability disabled"));
            }
            r[flag] = json!(true);
        }
    }
    if let Some(context) = o.get("context") {
        if r.get("context").is_some() {
            return Err(invalid("duplicate ASR context"));
        }
        let mut messages = vec![];
        for msg in context
            .as_array()
            .ok_or_else(|| invalid("expected context array"))?
        {
            let kind = match msg["role"].as_str() {
                Some("user") => "input_text",
                Some("assistant") => "text",
                _ => return Err(invalid("invalid context role")),
            };
            let text = msg["text"]
                .as_str()
                .ok_or_else(|| invalid("missing context text"))?;
            messages.push(json!({"role":msg["role"],"content":[{"type":kind,"text":text}]}));
        }
        r["context"] = Value::Array(messages);
    }
    validate(r, vad, delay)?;
    let input = json!({
        "format": {"type": format, "rate": rate},
        "transcription": transcription,
        "turn_detection": turn,
    });
    let payload = json!({
        "session": {"type": "transcription", "audio": {"input": input}},
        "extension": ext,
    });
    Ok(Config {
        payload,
        vad,
        pcm: crate::metering::pcm16(request.format, rate, 1),
    })
}

#[allow(clippy::result_large_err)] // justified: shared protocol error
fn validate(r: &Value, vad: bool, delay: &str) -> Result<(), ProtocolError> {
    if !vad
        && [
            "show_volume",
            "enable_emotion_detection",
            "enable_gender_detection",
            "enable_age_detection",
        ]
        .iter()
        .any(|k| r[k] == true)
    {
        return Err(invalid("attribute detection requires server_vad"));
    }
    if r["enable_poi_fc"] == true
        && !r
            .pointer("/corpus/context/loc_info/city_name")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    {
        return Err(invalid("enable_poi_fc requires city_name"));
    }
    let mut images = 0;
    if let Some(context) = r.get("context") {
        for message in context
            .as_array()
            .ok_or_else(|| invalid("expected context array"))?
        {
            if !matches!(message["role"].as_str(), Some("user" | "assistant")) {
                return Err(invalid("invalid context role"));
            }
            for part in message["content"]
                .as_array()
                .ok_or_else(|| invalid("expected context content array"))?
            {
                match part["type"].as_str() {
                    Some("input_image")
                        if part["input_image"].as_str().is_some_and(|url| {
                            url.starts_with("https://") || url.starts_with("http://")
                        }) =>
                    {
                        images += 1
                    }
                    Some("text" | "input_text") if part["text"].is_string() => {}
                    _ => return Err(invalid("invalid context content")),
                }
            }
        }
    }
    if images > 1 {
        return Err(invalid("only one context image is supported"));
    }
    if delay == "low"
        && (images > 0
            || ["enable_speaker_info", "enable_poi_fc", "enable_music_fc"]
                .iter()
                .any(|k| r[k] == true))
    {
        return Err(invalid(
            "speaker, image, POI and music require medium or high delay",
        ));
    }
    Ok(())
}
