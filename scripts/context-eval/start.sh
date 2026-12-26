#!/usr/bin/env bash
set -euo pipefail
cd "$RUNNER_TEMP"
curl -fLsS --retry 2 --max-time 180 -o model.gguf https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf
echo "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e  model.gguf" | sha256sum -c -
img=ghcr.io/ggml-org/llama.cpp@sha256:0bdbfe8a95b3dfb83830697b688eaf14dbd2ca890eab3eb88626d7d42e28d1e9
docker pull "$img"
docker inspect --format '{{index .RepoDigests 0}}' "$img"
docker run -d --name qwen -p 127.0.0.1:8080:8080 -v "$PWD/model.gguf:/model.gguf:ro" "$img" -m /model.gguf --host 0.0.0.0 --port 8080 -c 16384 -np 1 -t "$(nproc)" --cache-ram 0
for i in {1..60}; do if curl -fs http://127.0.0.1:8080/health; then break; fi; sleep 1; done
curl -fsS http://127.0.0.1:8080/completion -d '{"prompt":"<|im_start|>user\nWhat is 2 + 2? Answer only a number.<|im_end|>\n<|im_start|>assistant\n","n_predict":10,"temperature":0,"cache_prompt":false}' -H "Content-Type: application/json" | jq -c '{content,tokens_predicted,tokens_evaluated,timings}'
