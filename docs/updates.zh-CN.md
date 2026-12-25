# QShell 签名更新发布说明

## 一次性配置

- 客户端从 `GaryQK/QShell` 的公开 GitHub Releases 读取稳定版和 `latest.json`。如迁移仓库，需要同时修改 `src-tauri/src/updates.rs`、`src-tauri/tauri.conf.json`、设置页的发布链接和发布工作流。
- `src-tauri/tauri.conf.json` 中的 `plugins.updater.pubkey` 是客户端固定的验签公钥。将对应的**私钥文件内容**（不是文件路径，也不是 `.pub`）存入仓库 **Settings → Secrets and variables → Actions** 下的 `TAURI_SIGNING_PRIVATE_KEY`。若私钥加密，还要设置 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`；无密码时留空。只授权可信维护者修改发布工作流和推送发布标签。
- 不要提交私钥、将私钥写入日志或粘贴到聊天中。私钥应加密离线备份。丢失私钥后，旧客户端无法信任用另一把私钥签署的更新。若更换公钥，需先用原私钥发布内置新公钥的过渡版本。
- 本地常规构建不需要私钥。签名仅用于桌面端发布；Android 仍使用自己的应用签名流程。

## 发布新版本

1. 将 `package.json`、`src-tauri/Cargo.toml` 和 `src-tauri/tauri.conf.json` 版本改为相同的稳定版号，比如 `0.1.1`。运行 `cargo check --manifest-path src-tauri/Cargo.toml` 更新 `Cargo.lock`，提交代码和锁文件。
2. 在目标提交上创建并推送同版本标签，比如 `v0.1.1`。发布工作流验证版本号，并在配置了签名私钥时启用 `createUpdaterArtifacts`，依次合并各桌面平台到同一个 `latest.json`。没有私钥时只生成手动下载版本，不会绕过签名验证。
3. 检查草稿包含各平台安装包、签名和 `latest.json`。清单版本及各平台 `url` 里的标签应匹配；`signature` 是对应 `.sig` 的内容。检查 Windows、macOS 和 Linux 的目标架构。填写发布说明，确认后发布为公开稳定版，不要将预发布版设为正式版。
4. 在装有旧版的测试设备上执行“检查更新”，验证版本、下载、签名、安装及重启后的版本。使用安装版验证，单独拷贝的便携 EXE 不一定会被系统安装程序原地覆盖。

## 排查

- GitHub 最新稳定版 API 返回 404 时，客户端显示“尚未找到公开的稳定版本”，并不代表已是最新版。私有仓库、未发布的草稿或仅有预发布版均需检查。
- 仅有手动下载入口：确认 `latest.json` 已附加到正式版，并存在该平台的安装包。签名、公钥或版本不匹配时应重新核对发布产物，不应关闭验证。
- 退出时安装是本机选项，不会同步到其他设备。只对已完成校验的包生效；如果保险库上锁或仍有活动任务会跳过安装。请先结束任务并保存工作。
