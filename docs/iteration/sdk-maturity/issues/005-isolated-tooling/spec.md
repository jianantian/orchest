# #521 · 独立安装验收工具

## 背景

从 #520 的固定提交导出后，根项目的 npm ci 在离线缓存下成功，联网解析时却因三个可选平台包缺少锁文件记录而失败。验收消费项目只需要 TypeScript 编译器和 Node 类型。

## 目标与范围

独立安装消费侧工具，保持根项目、发版流程和 SDK 版本不变。

## 验收条件

- [x] 只导出 Orchest 示例和测试即可按 README 运行，无需仓库根清单、工作区 node_modules 或其他产品。
- [x] 在临时消费项目固定 TypeScript 工具版本。普通安装和使用已填充的缓存均通过三类场景。

## 结果

macOS arm64、Node 22、npm 10。仅从 Git 导出 examples/sdk-maturity 和 crates/orchest/tests。npm 常规解析和随后强制离线安装各跑一轮，Rust 和 Python 使用已有注册表缓存。两轮均通过 17 项契约及 7 个审批恢复入口，三个 SDK 各通过 9 组运行交付与 6 组单次调用。详见[复现步骤](../../../../../examples/sdk-maturity/README.md#在仓外复现)。

根项目的可选平台包仍按原发布流程处理，见 [SDK 工作流](../../../../../.github/workflows/sdk.yml)。独立检查不需要运行根项目的 npm ci。
