# resources（开发期）

把 Rust sidecar 构建产物拷到这里，命名为 `yiemby-sidecar.exe`：

```
electron/resources/yiemby-sidecar.exe
```

- 开发运行：主进程默认从这里启动 sidecar；也可以不拷，改用环境变量
  `YIEMBY_SIDECAR_PATH` 直接指向构建输出路径。
- 打包：electron-builder 的 `extraResources` 把它打进安装目录的
  `resources/yiemby-sidecar.exe`（连同 `../src-tauri/resources/` 下的
  `mpv/`、`shaders/`、`mpv-scripts/`）。文件缺失时打包会直接失败，
  这是故意的——防发出没有后端的空包。
- exe 本身不入库（`.gitignore` 已忽略 `resources/*.exe`）。
