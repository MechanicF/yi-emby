# mpv 占位

打包时把 Windows 版 `mpv.exe`（及同目录依赖 dll，如有）放入本目录，
运行时代码优先从 resource 目录 `mpv/mpv.exe` 查找，其次 exe 同目录，
最后 PATH。mpv 本体不随源码提交。
