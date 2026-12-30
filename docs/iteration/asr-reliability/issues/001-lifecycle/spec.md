# P0 流式 ASR 启动、收尾超时与取消

## 背景
Murmur 的尾延迟存在长尾，调用方还需要在上游无响应时回收后台连接。 见 [Murmur 评测](https://github.com/jianantian/murmur/issues/1#issuecomment-8229636923)。

## 目标和范围
统一内置流式 ASR 的生命周期，保留正常 finish 和句中 finalize。

## 验收
- [ ] 可独立选择启动及收尾超时。未设置不增加时限，SDK 控制字段不进入上游。
- [ ] 取消或丢弃事件接收端可以中止阻塞中的驱动。超时与主动取消可区分，Python 和 Node 可取消。
