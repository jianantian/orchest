# #454 阿里云流式识别默认模型

## Background

现有目录和直接构建入口使用 3.0，默认模型需升级到 3.1。

## Goal

Rust、Python 和 Node 通过同一目录选择 3.1。保留旧模型及一次性识别行为。

## Acceptance Criteria

- [x] 未指定流式模型时选中 qwen-audio-3.1-asr-flash-streaming，显式 3.0 仍可用。
- [x] 3.1 不使用 3.0 价格。标准双句录音实测与回放通过。

## Plan

1. 更新流式目录、直接构建默认值和 SDK 指南。
2. 核对模型选择、价格隔离及阿里云 ASR 契约。
