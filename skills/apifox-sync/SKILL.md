---
name: apifox-sync
description: 使用本地封装的 openidea-apifox-sync CLI（apifox-gen）按 Java 类或单个 API 同步接口文档到 Apifox，自动复用 OpenIDEA 插件保存的项目绑定、覆盖策略、规则配置与系统钥匙串令牌。当新增或修改 Java Controller/Feign/JAX-RS 接口或需要将接口文档同步/预览到 Apifox 时使用。
---

# Apifox Sync（按 Java 类 / 单个 API 同步）

将指定 Java 类或单个 API 直接同步到 Apifox（不依赖 OpenIDEA 或 Java 服务启动）。
项目所需参数（`projectId`、`branchId`、`moduleId`、`folderId`、覆盖策略、命名规则、`server`、访问令牌）默认全部复用 OpenIDEA `lidengyin.apifox-sync` 插件配置，调用时只需传入类或 API。

## 可执行文件与构建

- 已链接到 `PATH`：`apifox-gen`（`/Users/yangyang/.local/bin/apifox-gen` → `/Users/yangyang/IdeaProjects/openidea-apifox-sync/core/target/release/apifox-gen`）
- 若修改了插件核心源码需重新编译（不改环境变量）：
  ```sh
  RUSTUP_HOME=/Users/yangyang/.rustup CARGO_HOME=/Users/yangyang/.cargo \
    /Users/yangyang/.cargo/bin/cargo build --release \
    --manifest-path /Users/yangyang/IdeaProjects/openidea-apifox-sync/core/Cargo.toml \
    --bin apifox-gen
  ```
- 运行核心测试：
  ```sh
  RUSTUP_HOME=/Users/yangyang/.rustup CARGO_HOME=/Users/yangyang/.cargo \
    /Users/yangyang/.cargo/bin/cargo test \
    --manifest-path /Users/yangyang/IdeaProjects/openidea-apifox-sync/core/Cargo.toml
  ```

## 标准工作流（AI 推荐调用方式）

1. **改完接口后先预览（可选，安全无副作用，不读钥匙串）**：
   ```sh
   apifox-gen --class DutyController --dry-run --format json
   ```
2. **按 Java 类同步**（支持简单类名、全限定名、相对/绝对 `.java` 路径；可重复传多个 `--class`）：
   ```sh
   apifox-gen --class SysHomeController --format json
   apifox-gen --class com.smart.system.controller.SysHomeController --format json
   apifox-gen --class smart-system/src/main/java/com/smart/system/controller/SysHomeController.java --format json
   ```
3. **按单个 API 同步**（支持 `METHOD /path`、`ClassName#method`、`--class` + `method`、唯一 `/path`；可重复传多个 `--api`）：
   ```sh
   apifox-gen --api "POST /home/statistics/config" --format json
   apifox-gen --api "SysHomeController#getHomeConfig" --format json
   apifox-gen --class SysHomeController --api getHomeConfig --format json
   ```
4. **精确删除远端已移除的接口**（走 `apifox-cli 2.2.12` 同款 `http-apis` 接口，绝不对局部同步开启 `deleteUnmatchedResources`）：
   ```sh
   # 先预演（读取远端列表定位 endpointId，不执行 DELETE）
   apifox-gen --delete "POST /home/old" --dry-run --format json
   # 确认 ID 唯一无误后执行删除（可重复传多个 --delete）
   apifox-gen --delete "POST /home/old" --format json
   # 仓库绑定了多个不同 Apifox 项目时，补 --code-module 或 --project 指定目标
   apifox-gen --delete "POST /pai/duty/old" --code-module smart-new-pai --dry-run --format json
   ```
5. **指定其他本地仓库或临时目标项目**：
   ```sh
   # 指定其他仓库（在子模块目录执行也会自动向上查找项目根绑定）
   apifox-gen --root /path/to/repo --class XxxController --format json
   # 临时覆盖目标 Apifox 项目（忽略绑定，仍复用全局上传选项与钥匙串令牌）
   apifox-gen --class DutyController --project <Apifox项目ID> [--branch <分支ID>] [--module <模块ID>] [--server <URL>] --format json
   ```

## 配置、规则与令牌复用顺序

- **项目绑定**（从 `--root` 或当前目录向上查找，不与 `.apifox-sync.json` 合并）：
  1. OpenIDEA 插件存储（`ai.l0ng.openidea/plugins/.data/lidengyin.apifox-sync/storage/` 中的 `apifox.mappings:<root>`）
  2. 项目根 `.apifox-sync.json`
  3. OpenIDEA 旧版单项目键（`apifox.project_id:<root>`）
- **全局上传选项与服务器地址**：OpenIDEA `settings.toml` 中 `plugins."lidengyin.apifox-sync"`（`endpointMode`、`schemaMode`、`naming`、`updateFolder`、`server`）及 `apifox.server:<root>`（可通过 `OPENIDEA_DATA_DIR` 覆盖数据目录）。
- **规则与上下文路径**：共用插件 `RuleBook::load`，读取 `.apifox-helper.properties` / `.apifox-uploader.config`（含 `class.prefix.path`、`module`、`folder.name`、`method.return`、`properties.additional`、`http.timeOut`）及 `application.*` / `bootstrap.*` 的 `context-path`（已应用 `class.prefix.path` 时不重复叠加）。
- **访问令牌**（仅真实上传时读取，绝不写入命令行参数、日志或 JSON）：
  1. 环境变量 `APIFOX_TOKEN`
  2. macOS 系统钥匙串（service: `ai.l0ng.openidea.plugin.lidengyin.apifox-sync`, account: `apifox_token`）

## 结果判断与异常处理

- 始终优先使用 `--format json`；以退出码 `0` 且 JSON 中 `"ok": true` 作为成功依据。
- **未绑定模块**：报错会列出未绑定的 `METHOD path (source [module=...])`。只要 OpenIDEA 存储里该项目已有任意绑定，`.apifox-sync.json` 就不会合并生效；需在 OpenIDEA「绑定 Apifox 项目」中补绑，或临时传 `--project <ID>`。
- **类不包含接口**：传入 DTO/BO 等非接口类时会直接报错退出（不会退化为扫描整个模块）。
- **类名或路径有歧义**：按提示改用全限定名 / 相对路径，或补上 HTTP 方法（如 `POST /pai/duty/page`）。
- **未匹配到 API**：注意 `class.prefix.path` / `context-path` 会拼到最终路径前；按报错中列出的候选路径 / `operationId` 重新调用。
- **脚本规则提示**：`rules.skippedScripts > 0` 属正常现象，与 OpenIDEA 插件一致，`groovy:` / `js:` 脚本规则不会执行。
- **Apifox 返回全 0 计数**：视为失败（退出码非 0），`warnings` 会附带原始响应片段，检查目标分支、模块或目录配置。
- **仅导出本地文件**：传 `--json <路径>` 或 `--yaml <路径>` 且未传 `--sync` 时只导出文件不上传；加 `--sync` 可同时导出并上传。
- **其他未支持的 CLI 覆盖项**：目录 ID、覆盖策略、`naming`、`updateFolder` 当前复用 OpenIDEA `settings.toml` / 绑定配置，暂不通过 CLI 参数单独覆盖。
- **删除远端接口注意事项**：
  - `--delete` 严格要求 `"METHOD /path"`，不支持模糊匹配，也不能与 `--class`/`--api` 同次混用；远端命中 0 条或多条都会报错中止，防止误删。
  - 实测 macOS 上 OpenIDEA 写入的钥匙串项带访问控制（ACL），外部进程调 `security find-generic-password -w` 可能弹窗等待或失败；遇阻时可在钥匙串弹窗选「始终允许」，或在调用时临时通过环境变量 `APIFOX_TOKEN` 传入令牌。
