# 流式 ASR 可靠性

Murmur 的每组十条录音暴露了尾延迟波动，尚不能定位供应商或宿主责任。目标是让调用方能结束无响应的会话并分开测量本地耗时和音频偏移。只改 Orchest，不设业务阈值、不重试、不改变供应商参数。

按顺序实施 [#566](issues/001-lifecycle/spec.md)、[#567](issues/002-diagnostics/spec.md)、[#568](issues/003-timing/spec.md)、[#569](issues/004-segments/spec.md)。六条内置 ASR 流路径共用 options.orchest_stream，独立支持 startup_timeout_ms、finish_timeout_ms、diagnostics、timing。沿用 extras。未开启时不增加事件。收尾从驱动读完输入开始，不含排队。启动从调用到返回句柄，具体握手以各协议为准。取消与正常结束分离。

验收使用虚拟时钟、离线帧回放、已安装绑定及工作区检查。实际供应商延迟改进不属于本轮验收。
