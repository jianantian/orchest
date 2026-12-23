# Streaming ASR recordings (#353)

Run `cargo test -p orchest-provider-stream --test asr_contract` offline.
Each dialect keeps its hand-written `hello.jsonl` for edge cases. Aliyun, Volcengine, Deepgram and ElevenLabs also require a real
`recorded.jsonl`. Soniox still needs a successful recording. Add each completed dialect to `RECORDED` in
`tests/asr_contract/recordings.rs` so deleting its recording fails CI.

## Reproduction

On macOS with Samantha and FFmpeg installed, generate the synthetic input
locally. The script prints the SHA-256 of the raw 16 kHz mono PCM16LE bytes.
Compare it with `standard.sha256`. A different voice or resampler version can
change the bytes. Reuse the original PCM in that case. Audio stays local.

```sh
scripts/make-asr-audio.sh /tmp/standard.pcm
# Export DASHSCOPE_API_KEY and VOLCENGINE_API_KEY in the calling shell.
scripts/record-asr-fixture.sh aliyun /tmp/standard.pcm --model qwen-audio-3.0-asr-flash-streaming
# Export DEEPGRAM_API_KEY and ELEVENLABS_API_KEY for these two recordings.
scripts/record-asr-fixture.sh deepgram /tmp/standard.pcm
scripts/record-asr-fixture.sh elevenlabs /tmp/standard.pcm
scripts/record-asr-fixture.sh volcengine /tmp/standard.pcm \
  --key-env VOLCENGINE_API_KEY \
  --api-url wss://openspeech.bytedance.com/api/v3/sauc/bigmodel_async \
  --option resource_id=volc.seedasr.sauc.duration \
  --request-option end_window_size=800
```

The service receives 100 ms chunks for 6.5 seconds. “Hello world” starts at
200 ms. Finalize follows at 1300 ms. “How are you?” starts at 4500 ms.
Aliyun and Volcengine return a nonfatal UnsupportedOption from the adapter for
Finalize and continue streaming. Volcengine's default semantic segmentation
combined both sentences in a live run. The explicit silence window requests
two VAD turns for this test without changing the adapter's defaults.

Deepgram nova-3 and ElevenLabs scribe-v2-realtime accepted Finalize and
returned the second turn on the same connection. For Soniox, set
`SONIOX_API_KEY` and run the script with dialect `soniox` after funding
the organization. The last live attempt returned code 402. Check the model and endpoint before
running. Recording sends audio to a paid service. Inspect the redacted diff
before committing. Only input sizes, frame kinds, metadata and redacted
downlink content are needed for replay.
