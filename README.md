# LegionKit

> **纯原生 Rust 重写的联想拯救者（Lenovo Legion）超轻量化控制工具**
> 致敬开源项目 [BartoszCichecki/LenovoLegionToolkit](https://github.com/BartoszCichecki/LenovoLegionToolkit)，专为追求**极致响应、极低开销、后台零 CPU 占用**的拯救者用户打造（已于 **Lenovo Legion Y7000P IRX9 / i7-14650HX / RTX 4060 / Windows 11** 实机验证）。

![LegionKit Dashboard](docs/dashboard.png)

## 实测性能指标（Legion Y7000P IRX9）

| 指标 | 实测表现 |
| --- | --- |
| **单文件可执行程序体积** | **591.5 KB (0.58 MB)**（无任何外部运行时依赖） |
| **托盘后台待机 CPU 占用** | **0.00%**（隐藏后完全挂起所有传感器采样，仅内核事件驱动） |
| **托盘后台私有内存** | **~5.3 MB**（隐藏时自动释放离屏位图并回收工作集） |
| **主界面打开实时监控 CPU 占用** | **~0.06%**（1.5s 采样间隔，单画刷复用 + 离屏双缓冲 Direct2D） |
| **托盘唤出响应速度** | **瞬时（< 20 ms）**（内存快照首帧直出，无同步 WMI 阻塞） |

## 为什么重写？

原版 Lenovo Legion Toolkit 基于 .NET + WPF 构建，且作者已停止维护：
- 冷启动及从系统托盘唤出窗口延迟明显
- 窗口打开后每秒反复创建 WMI 查询 + 重复加载/卸载 NVAPI + WPF 动画刷新，造成持续偏高的 CPU 占用
- 附带老机型兼容包、驱动下载器、保修查询等日常用不到的冗余功能

**LegionKit 的架构设计：**
1. **单文件原生 Rust（< 600 KB）**：零 .NET Runtime、零 WPF、零 WebView2 / Electron。
2. **原生 Win32 + Direct2D 软件光栅渲染 + DirectWrite ClearType**：
   - 纯 CPU 软件光栅绘制，**绝不会误唤醒混合模式下的 NVIDIA 独立显卡**
   - 原生跟随 Windows 11 深色/浅色主题与 Per-Monitor DPI v2 高分屏缩放
3. **持久 COM `IWbemServices` 连接 + 实例路径缓存**：启动时一次性发现 `__RELPATH`，后续所有硬件读写直接 `ExecMethod`。
4. **事件驱动 + 零轮询后台**：
   - 最小化到托盘立即彻底挂起传感器线程（`0.00%` CPU）
   - 电源插拔自动化由 Win32 `WM_POWERBROADCAST` 广播直接驱动
   - `Fn+Q` 性能模式切换由 WMI 内核通知直接同步
   - 独显状态先用 NVAPI `GetCurrentPstate` 检测，独显休眠时绝不调用 NVML 唤醒

## 核心功能

- **仪表盘与实时监控**：CPU / GPU 温度、占用、频率、独显实时功耗（W）、风扇转速（RPM）与温度曲线图
- **性能模式与 `Fn+Q` 同步**：安静 / 均衡（含 AI 调优开关）/ 野兽 / 自定义，托盘与标题栏图标随模式实时变色
- **自定义性能 (GodMode V2)**：
  - 自动读取 BIOS 能力范围（`LENOVO_CAPABILITY_DATA_01` + `LENOVO_DISCRETE_DATA`）
  - CPU PL1 / PL2 / Cross-Load / PL1 Tau / 温度墙交互滑块
  - GPU cTGP / Dynamic Boost / 温度墙 / 功耗偏移交互滑块
  - **10 段交互式自定义风扇曲线编辑器**（带安全下限保护与单调递增校验）+ 一键风扇全速（狂暴散热）
- **显卡与屏幕**：混合模式 / 纯核显 / 混合自动 / 独显直连、刷新率一键切换（自动过滤虚拟显示器）、OverDrive 响应加速、Windows HDR 开关、**强制休眠独显（安全过滤系统 Shell 进程）**、重启独显设备
- **电池与供电**：电池健康度、实时充放电功率（W）、电池温度、循环次数、养护/常规/快充切换、关机 USB 供电、接电自动开机、Windows 电源计划切换与联动
- **自动化与快捷托盘**：
  - 插电 / 拔电自动切换性能模式与刷新率
  - 首次启动自动（只读）导入旧版 `LenovoLegionToolkit` 的 `godmode.json`、`automation.json` 与基本设置
  - 原生 Win32 托盘右键快捷菜单 + 底部无焦点 OSD 浮窗提示
  - 支持通过系统计划任务免 UAC 弹窗开机静默自启

## 下载与使用

直接前往 [Releases](https://github.com/HanKuCha/LegionKit/releases) 下载 `LegionKit.exe`，双击运行即可（内置管理员权限清单，无需安装）。

支持命令行参数：
- `LegionKit.exe --minimized`：静默最小化到系统托盘启动
- `LegionKit.exe --self-test report.txt`：执行只读硬件接口与延迟自检

## 从源码构建

需要 Rust MSVC 工具链（`x86_64-pc-windows-msvc`）与 Visual Studio Build Tools：

```powershell
cargo build --release
```

编译产物位于 `target\release\LegionKit.exe`。

## 开源协议

MIT License
