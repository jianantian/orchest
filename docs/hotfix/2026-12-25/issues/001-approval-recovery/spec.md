# #458 SQLite 会话写锁和审批恢复

## 背景

同一提交 ebf43996 在 Linux CI 两次运行中分别于
[更正输入](https://github.com/jianantian/orchest/actions/runs/51623257908/attempts/1)
和[批准](https://github.com/jianantian/orchest/actions/runs/51623257908/attempts/2)
收到 Busy。两次调用均在上一个写操作完成后发起。

## 范围

定位 SQLite 会话写锁冲突，保留离线更正和审批的互斥、幂等及崩溃恢复语义。
不放宽真实冲突，不通过重试 Busy、休眠或串行化测试来规避竞争。

## 验收标准

- [x] 复现并区分写锁竞争和事件序号冲突。
- [x] 对同一数据库和会话，最后一个写租约持有者退出后可立即重新获取，
      即使并行启动子进程留下了临时的重复文件描述符。
- [x] 活跃租约仍拒绝第二写入者，旧描述符的关闭不影响新租约。
- [x] 原始 approval_recovery 并行场景、真实跨进程互斥和崩溃恢复测试通过。

## 计划

1. 对照 CI 日志，检查 input::request、approval::decide 和 SQLite 写租约。
2. 用可控的文件描述符生命周期在真实锁路径上编写失败回归。
3. 修正租约释放并重复运行单元、集成和工作区测试。

## 诊断证据

`input::request` 和 `approval::decide` 都先获取写租约。旧实现仅在丢弃
`SqliteSessionWriter` 时关闭文件。[flock](https://man7.org/linux/man-pages/man2/flock.2.html)
绑定到打开的文件描述（open file description）。并发启动无关子进程时，
子进程会短暂共享它，直到 exec 才关闭带 CLOEXEC 的描述符。此时所有 Rust
租约可以都已释放，而新的独立打开仍可能返回 EAGAIN。该错误依次映射为
`WriterConflict` 和 `Busy`，在尝试写入事件之前就已发生。

- 在原始 `journey::four_stages` 进程中临时复制第 1 或第 2 个写锁文件描述符，
  分别复现 journey.rs 第 115 行的输入更正失败和第 148 行的审批失败。
  不复制时通过。相同实验在修复后均通过。临时探针已移除。
- 在 Linux ARM64 上保留 `journey::four_stages` 和 `hard_exit` 并行运行，用 strace
  将 execve 入口延迟 12 ms。旧版第 15 轮在第 115 行返回 Busy。以下为
  同一锁文件的系统调用记录，单位为毫秒，时间相对首次更正的加锁时刻。

| 时间 | 系统调用与结果 |
| --- | --- |
| 0.000 | flock 成功获取独占锁 |
| 9.964 | 另一线程 clone3 启动 crash_child |
| 12.764 | 父进程 close 成功 |
| 13.140 | 同一会话再次 flock 返回 EAGAIN |
| 22.769 | 子进程 execve 完成 |

将 execve 入口延迟 20 ms 后，旧版完整并行测试的 `flush_failure` 也曾在第 282 行
返回 WriterConflict，具有相同的系统调用顺序。

最后一个租约在持锁进程中析构时主动解锁，再由 File 关闭描述符。
Unix 子进程销毁继承副本时禁止代替父进程解锁。原有非阻塞获取、锁文件路径、
崩溃退出依赖 OS 关闭描述符的机制均保留。

## 离线复验

```sh
cargo test -p orchest --features sqlite-session --lib writer_handoff
cargo test -p orchest --features sqlite-session --test approval_recovery --test approval_store --test session_inspection --test reliable_store --test reliable_recovery
```

工作区 CI 默认运行上述回归。单独测试 orchest 时需要显式开启 sqlite-session。

Linux 上可用下列命令放大竞争窗口。将 BIN 设为 cargo test --no-run 输出的
approval_recovery 可执行文件路径。延迟只用于诊断，旧版复现轮次取决于调度。

```sh
strace -f -ttt -y -e trace=flock,clone,clone3,close,execve -e inject=execve:delay_enter=8ms -o /tmp/approval.trace "$BIN"
strace -f -ttt -y -e trace=flock,clone3,close,execve -e inject=execve:delay_enter=12ms -o /tmp/journey.trace "$BIN" --skip flush_failure
```

| Linux ARM64 用例 | 旧版 | 修复后 |
| --- | --- | --- |
| 完整并行测试，延迟 8 ms | 第 5 轮在第 115 行 Busy | 25/25 通过 |
| 聚焦 four_stages 与 hard_exit，延迟 12 ms | 第 15 轮在第 115 行 Busy | 20/20 通过 |

不加延迟时，macOS 和 Linux ARM64 上旧版和修复版的默认并行测试各通过
100/100 轮。常规压力测试单独不足以排除问题，因此将重复描述符的确定性
回归加入 SQLite 单元测试。默认忽略的跨语言安装包测试未计入这些轮次。
