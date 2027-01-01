# Orchest SDK 候选包

这是本地验收用的候选制品，尚未推送到公开注册表。使用 macOS arm64、Python 3.12、Node 22、Cargo 1.99 验证。先对照随包提供方单独给出的压缩包摘要，再在解压目录校验全部包。

```bash
(cd packages && shasum -a 256 -c ../SHA256SUMS)
```

日常验收使用 Orchest 自有消费者和旧会话样本，无需产品代码、私有依赖或业务库。下方的单一产品联调示例按需使用，不影响独立安装和升级检查。

## Python 与 Node

在独立环境使用随包的 wheel，npm 需要同时安装主包和匹配平台的原生包。此处 Node 命令在新建的空目录安装。

```bash
python3.12 -m venv sdk-env
sdk-env/bin/python -m pip install --no-index packages/*.whl
mkdir consumer
(cd consumer && npm init -y >/dev/null && npm install --offline --ignore-scripts --no-audit --no-fund ../packages/*.tgz)
```

## 旧会话

先停写、按 SQLite 备份流程保留一致副本和原审批目录。运行检查，重新读取接管位置，核对业务身份、策略和工具版本。已派发但未确认的操作先对账。模型返回 run_completed 或审批流程 settled 都不能单独证明外部动作成功。unknown 必须保持未决，禁止盲目重新派发。

先以原策略恢复旧会话。所有读写端同步升级后再在新会话显式启用受管上下文，每次恢复都要重授历史访问权。旧端无法检查受管标记，回退时隔离新库，核对外部效果再决定如何恢复原备份。

仓库中的 upgrade.sh 使用正式 0.4.0 至 0.10.0 写入六种审批或恢复状态。0.5.0 起各加一组受管上下文，共 48 组。用候选 Rust、Node 分别检查 Python 恢复前后的审批与已提交结果。Rust 另将每组轨迹写入独立目录，恢复后验证原范围重导不变且只有一条新增结果。原版 Python 再次只读核对升级后的审批结果，不尝试接管新工作。设置 ATIF_PYTHON 指向装有 atif[pydantic]==2.0.0 的解释器时，脚本还会校验全部 96 份文档并对照终态和来源。归档验证脚本位于源码仓库，宿主验收压缩包只包含预构建包、镜像索引和接入检查。

## 可选联调 · galac

仅用于定位具体兼容问题或确认共同需求。记录候选包摘要、宿主提交与锁文件版本，使用固定快照，只读访问原仓库。先在原仓库用原锁文件完成依赖缓存，包含私有 Git 依赖。需要标准 crates.io sparse 缓存、Python 3.9+ 和可编译 galac 的 Rust 工具链。下列命令在解压目录创建临时注册表和一份 galac 已提交源码的副本。运行时保持解压目录位置不变。

```bash
python3 registry.py .
bash host.sh . /path/to/galac "${HOST_COMMIT:?请指定已获取的宿主提交 SHA}"
```

复查同一问题时沿用 host.commit 记录的提交。要求原依赖统一固定为 0.4.0、0.5.0、0.6.0、0.7.0、0.8.0、0.9.0 或 0.10.0。更新 galac-server 的 orchest、orchest-provider 和 orchest-protocol 三个精确版本以及存在时的 multivac 依赖，保留 llm 特性。仅在隔离副本对已知 ModelRetry 测试构造补 diagnostic: None。检查锁文件中的五个归档摘要，执行 Agent 单测和项目记忆集成用例。补充命令可在 host 目录使用 `cargo --offline --config "$PWD/../mirror.toml" tree --locked -p galac-server`。模拟注册表只为本地验收服务，不要提交它的配置、临时锁文件或向正式环境复制缓存。正式包发布后按最终版本号更新以上依赖，在官方注册表重新生成锁文件和验收。
