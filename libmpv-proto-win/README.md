# 壹Emby libmpv 原型（Windows）

electron-libmpv 纹理嵌入验证包，Electron 45.8.2。生产版壹Emby 不受影响。

## 怎么跑
解压 zip，双击 `YiEmbyLibmpvProto.exe`，点「打开文件」选一个视频（或拖进来）。
窗口下方诊断面板实时显示 backend / sharedTexture / hdrSupported / hwdec / 帧率 / 丢帧 / 帧类型。
日志写在 exe 同目录 `proto-log.json`，测完把这个文件发回来即可。

## 建议真机验的顺序
1. 普通 1080p 文件：看 `backend` 是不是 GPU 后端（angle-d3d11 / wgl-d3d11）、`sharedTexture=true`、`kinds` 里是 sharedTexture 不是 software、`hwdec` 是 d3d11va 系。
2. 暂停/播放连点、seek、全屏进出、切窗/最小化恢复、150% DPI 下控件和弹幕层是否正常。
3. Anime4K 开/关：看 vf-fps 和 dropped。
4. HDR10 文件：先关 HDR 播一遍，再点「HDR 开/关」重初始化播一遍，看 hdrSupported / hdrFrames / 画面亮度是否真 HDR。
5. 带 ASS 字幕的文件：字幕轨切换是否正常。

## 构建
GitHub Actions `build-windows-proto` workflow（windows-latest）自动编译原生模块、
下载 libmpv-2.dll、打包便携 zip 为 artifact。
