# CraftingTable

常驻后台的 Windows 桌面「临时工作台」。把临时便签、文件中转、剪贴板历史、自定义功能和局域网分享收进同一个轻量面板：一次快捷键或一次拖拽即可呼出，用完即走，需要长期保留时再显式保存。

![CraftingTable 主界面](./screenshots/main-window.png)

- 当前版本：**1.2.1**
- [下载最新版本](https://github.com/xiaopangxie123/CraftingTable/releases)
- [使用文档（Wiki）](https://github.com/xiaopangxie123/CraftingTable/wiki)
- [更新日志](./CHANGELOG.md)
- 平台：Windows 10 1809+ / Windows 11

> **关于维护**：作者学业繁忙，本项目随缘更新。开发过程使用 AI Coding，欢迎提交 Issue / PR，也欢迎 AI 参与贡献。

## 设计理念

> **你的工作空间，存在于一切操作之间。**
> *Your workspace, between everything.*

### 解决什么问题

电脑上的工作往往是多任务并行的：查资料、回消息、改文件、记待办、跨软件搬运内容。与手机有明确的前后台不同，桌面上的信息流更容易互相打断，导致：

- 临时任务和灵感容易被遗忘或混淆；
- 文件在软件之间流转要经历「找文件 → 复制 → 切换 → 粘贴」，修改后还要再来一遍；
- 剪贴板只有一份，覆盖后无法找回；
- 临时内容要么随手丢在桌面，要么被迫塞进正式笔记工具，增加整理负担。

CraftingTable 的定位是：**防打断、免复制、无缝衔接跨软件操作的临时工作台**。

### 四个核心原则

- **一次呼出**：`Alt+Space`、鼠标移到屏幕右侧中间、把文件拖到该区域，都能呼出面板。悬停只做临时预览，移开自动收起；点击窗口内部才固定。
- **临时优先**：便签默认只存在内存，文件默认只是索引。临时区是工作流缓冲，不是永久知识库。
- **索引代替复制**：拖入文件只记录源文件路径，不复制副本；拖出时从源文件读取最新内容，避免「改了文件还要重新搬一遍」。
- **低打扰、本地优先**：无边框、置顶、半透明面板；默认不发起任何对外网络请求；AI 仅在用户显式点击时访问配置的端点；局域网分享只在本机启动 HTTP 服务。

> 「升华」是低频的逃生舱，不是日常保存按钮。大部分临时内容完成即删，只有确需长期保留时才升华。

## 系统要求

- Windows 10 1809+ 或 Windows 11（x64）。
- WebView2 Runtime（Windows 11 通常自带；Windows 10 如缺失需安装）。

## 安装

1. 从 [Releases](https://github.com/xiaopangxie123/CraftingTable/releases) 下载 `CraftingTable_x.y.z_x64-setup.exe`（NSIS）或 `.msi`，按向导安装；
2. 或下载 `_portable.zip` 解压后直接运行 `CraftingTable.exe`；
3. 启动后程序常驻系统托盘，并在屏幕右侧显示面板。

> 当前版本未做代码签名，Windows 可能提示未知发布者。确认文件来源后选择「更多信息 → 仍要运行」。

## 快速上手

1. 按 `Alt+Space` 呼出面板。
2. 在「备忘」左侧写一条临时便签，支持 Markdown 与 Todo 复选框。
3. 把文件拖进面板，文件以索引形式出现在「文件」页。
4. 在任意软件中把文件条目拖出去即可使用；源文件更新后拖出的就是最新内容。
5. 需要长期保留的便签再点「升华」，其余内容用完即删。
6. 按 `Esc` 或再次按 `Alt+Space` 隐藏面板。

## 交互速查

<details>
<summary>展开查看全部快捷键与鼠标操作</summary>

| 操作 | 说明 |
| --- | --- |
| `Alt+Space` | 显示 / 隐藏主窗口（可在设置中改绑） |
| 鼠标移到屏幕右侧中间 | 临时呼出主窗口，移开自动收起 |
| 点击窗口内部 | 固定窗口，不再随鼠标移开自动收起 |
| 托盘图标左键 | 完全打开主窗口 |
| 托盘右键菜单 | 打开四个视图、设置，或关闭应用 |
| `Esc` | 窗口有焦点时隐藏 |
| 窗口外长按左键 300ms | 隐藏窗口（位移需小于 5px） |
| 拖动文件到屏幕右侧中间 | 显示虚线触发框；继续拖入即可呼出并导入 |
| 拖动文件到主窗口 | 窗口吸顶居中并高亮，放下后记录索引（单次最多 10 个） |
| 拖入文件夹 | 记录文件夹索引并显示内部文件数量；拖出时默认打包为 zip，可在设置中改为保持原结构 |
| 点击文件条目 | 用系统默认程序打开索引对应的源文件 |
| 拖出文件条目 | 默认从源文件复制最新内容；按住 Shift 为剪切（成功后移除索引） |
| `Ctrl+Z` | 输入框未聚焦时，撤销本次会话的文件清空 / 批量删除，或最近一次便签删除（最多保留最近 20 次） |
| 文本输入框右键 | 剪切 / 复制 / 粘贴 / 全选（应用内菜单，不弹出 WebView 默认菜单） |
| 便签正文右键 | AI 续写 / AI 优化描述（需先在设置中启用 AI） |
| 点击剪贴板条目 | 写回系统剪贴板 |
| 剪贴板条目「存为便签」 | 以该条内容新建临时便签，并切到备忘页聚焦编辑器 |
| 便签「推入剪贴板」 | 把当前正文写入系统剪贴板并加入剪贴板历史，随即跳到剪贴板页高亮该条 |
| 点击便签标题 | 直接修改标题；清空后回退为按正文首行生成，手动固定后不会被正文修改覆盖 |
| 临时便签「升华」 | 写入永久列表；失败保留临时便签并通知 |
| 批量操作 | 勾选后可批量升华或删除，「全选」一键勾选当前列表全部条目 |
| 临时便签停留时间 | 弹窗修改，支持 5 / 10 / 30 分钟、1 / 2 / 5 小时预设与自定义小时 / 分钟 / 秒（1 秒–720 小时），到期后变灰并提示升华 / 另存为 / 丢弃 |
| AI 识别停留时间 | 设置中手动开启；停止修改 3 秒后从正文识别时间并给出建议，正文改动会重新识别，需手动采用 |
| 临时便签「识图」 | 选择图片后用云端 OCR 识别文字，结果直接写入一条临时便签；焦点在便签列表区域时按 `Ctrl+V` 可直接识别剪贴板图片（需先在设置中启用） |
| 便签插入图片 | 在编辑区按 `Ctrl+V` 或右键「粘贴」插入剪贴板图片，也可手动编写 Markdown 图片语法；图片保存在数据目录 `images` 子目录，预览正常渲染，迁移数据目录时一并复制 |
| 「另存为」 | 导出 `.md`，不改变便签状态 |
| 文件「分享所选」 | 启动局域网分享，生成可配置下载次数与有效期的链接 |
| 文件行「分享」按钮 | 单独分享该文件；已有分享会话时追加文件，旧文件链接保持有效 |
| 设置 → 功能 → 收取 | 开启后用浏览器访问 `http://<本机 IP>:<端口>`（默认 8788，可自定义）发送文字，内容自动加入临时便签；可开启密码保护（默认关闭） |
| 设置 → 数据 → 删除数据 | 可选择只删数据库、只删图片或全部删除，需二次确认；删除数据库或全部后应用自动重启并恢复默认设置 |

</details>

## 更多文档

功能与开发细节已拆分到 Wiki，README 只保留上手所需的最小内容。

**功能详解**

- [备忘](https://github.com/xiaopangxie123/CraftingTable/wiki/Feature-Notes)：临时 / 永久、标题、升华、另存为、分类与标签
- [文件中转站](https://github.com/xiaopangxie123/CraftingTable/wiki/Feature-Files)
- [剪贴板历史](https://github.com/xiaopangxie123/CraftingTable/wiki/Feature-Clipboard)
- [自定义功能与宏](https://github.com/xiaopangxie123/CraftingTable/wiki/Feature-Actions)
- [AI 整理](https://github.com/xiaopangxie123/CraftingTable/wiki/Feature-AI)
- [文件分享](https://github.com/xiaopangxie123/CraftingTable/wiki/Feature-Share)
- [关机保护、习惯统计与设置](https://github.com/xiaopangxie123/CraftingTable/wiki/Feature-System)

**开发者**

- [架构概览](https://github.com/xiaopangxie123/CraftingTable/wiki/Dev-Architecture)
- [数据存储与迁移](https://github.com/xiaopangxie123/CraftingTable/wiki/Dev-Data-Storage)
- [参与贡献](https://github.com/xiaopangxie123/CraftingTable/wiki/Contributing)：技术栈、目录结构、开发命令、命令清单

## 数据与隐私

所有数据默认保存在本机 `%APPDATA%\com.craftingtable.app\`：SQLite 数据库、便签图片（`images` 子目录）、日志与迁移配置。临时便签只存在内存，退出即丢失；AI 仅在显式触发时发送所选内容；局域网分享只在本机启动 HTTP 服务。可在「设置 → 数据 → 删除数据」中选择只删数据库、只删图片或全部删除。详见 [数据存储与迁移](https://github.com/xiaopangxie123/CraftingTable/wiki/Dev-Data-Storage)。

## 常见问题

- **临时便签重启后不见了？** 这是预期设计。确需保留时使用「升华」或「另存为」。
- **`npm run tauri dev` 报 `cargo metadata ... program not found`？** Rust 未加入 `PATH`，见 [参与贡献](https://github.com/xiaopangxie123/CraftingTable/wiki/Contributing)。
- **窗口没有圆角 / 快捷键无效 / 分享链接打不开？** 见 [使用文档（Wiki）](https://github.com/xiaopangxie123/CraftingTable/wiki)。

## 第三方组件

- **[7-Zip](https://www.7-zip.org/)**（`src-tauri/resources/7z.dll`）：把文件夹拖出到资源管理器时用于现场打包 zip。运行时通过 `CreateObject` 动态加载原版 DLL，不修改其代码，用户可自行替换。

  许可证义务：7-Zip 的二进制再分发要求随附许可证信息，因此完整许可证（含 LGPL 主体、7z.dll 中部分代码的 LGPL + unRAR 限制、BSD 3-clause 与 BSD 2-clause 条款）随安装包分发在 `resources/7-Zip-License.txt`；unRAR 代码仅用于解压，不得用于开发 RAR/WinRAR 兼容压缩器。源码见 [7-Zip Source Code](https://www.7-zip.org/sdk.html)。感谢 Igor Pavlov 与 7-Zip 贡献者。

## 许可证

[MIT License](./LICENSE)
