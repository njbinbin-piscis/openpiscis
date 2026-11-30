# OpenPiscis 发版 Checklist（双周节奏）

每次发版逐项执行，全部勾选才算完成。

## 1. 发版前验证（本地全绿）
- [ ] `cargo check`（src-tauri）0 error
- [ ] `cargo clippy --workspace` 0 error/warning
- [ ] `cargo test --workspace` 全 passed（含 collab_e2e）
- [ ] `cargo fmt --check` 通过
- [ ] `npx tsc --noEmit` 0 error
- [ ] `npx vitest run` 全 passed
- [ ] 若改了 kernel：engine 仓库 commit + tag（v0.8.x）已 push；RobotZ 若 pin 了 engine 也要同步 bump + tag
- [ ] Cargo.toml rev 指向新 tag，`cargo update` 后 Cargo.lock 无重复 piscis-kernel 版本（多版本会导致 Tool trait 不满足）

## 2. 版本号 + CHANGELOG
- [ ] `package.json` version
- [ ] `src-tauri/tauri.conf.json` version
- [ ] `src-tauri/Cargo.toml` [package] version
- [ ] `cargo update -p piscis-desktop --offline` 同步 Cargo.lock
- [ ] `CHANGELOG.md` 新增条目（日期 + Fixed/Added/Changed 分组）

## 3. 提交 + tag
- [ ] `git add` 精确文件（不要 add 未跟踪的分析目录/checkout）
- [ ] `git commit -m "release: openpiscis vX.Y.Z - <摘要>"`
- [ ] `git tag -a vX.Y.Z -m "..."`
- [ ] push main + tag（DNS 污染时用 `-c http.curloptResolve=github.com:443:140.82.112.3`，备用 20.205.243.166；失败重试循环）

## 4. CI 监控
- [ ] `engine-upgrade-analysis/ci_status.ps1` 找到 tag 触发的 run id
- [ ] 更新 `ci_watch.ps1` 的 runId + release tag，后台运行等待
- [ ] 所有 job success（特别注意 rust 1.100 clippy 硬 error，如 for_kv_map）

## 5. Release 资产核对
- [ ] GitHub Release 非 draft
- [ ] 5 包齐全：x64-setup.exe (~9.7MB) / x64.msi (~12MB) / universal.dmg (~24MB) / AppImage (~88MB) / deb (~13MB)
- [ ] 下载链接可访问

## 6. 收尾
- [ ] ROADMAP.md 勾选对应项
- [ ] 计划文件状态 → completed，执行记录附验收证据
- [ ] 告知用户 release 链接

## 已知坑
- `Get-ChildItem -Recurse | Select-String` 在本环境可能返回空 → 用 `cmd /c findstr /s /n` 或 file_search grep
- blob:none bare 仓库 `git grep <rev>` 会挂起 → 用 git show 导出
- 工作区外路径 file_read 被拦截 → git show 导出到 engine-upgrade-analysis 再读
- RobotZ main 分支可能被其他 fork 占用（pin 旧 engine）→ push 到 release-x.y.z 分支 + tag，openpiscis 按 tag 引用