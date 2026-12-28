//! `apifox-gen` — scan a Java project or sync a single Java class / API to Apifox.
//!
//! AI/automation mode reuses the OpenIDEA plugin's stored bindings, settings,
//! `.apifox-helper.properties` rules, `context-path`, and OS keychain token so
//! callers only need to pass `--class` or `--api`.
//!
//! Legacy export mode (`apifox-gen <项目目录> [--json ...] [--yaml ...] ...`)
//! remains fully compatible.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use apifox_core::sync_cli::{self, ApiSelector, Binding, ProjectConfig, KEYCHAIN_SERVICE};
use apifox_core::{apifox, openapi, prefix_endpoint, select_endpoints};
use serde_json::{json, Value};

#[derive(Default)]
struct CliArgs {
    dir: Option<String>,
    root: Option<String>,
    out_json: Option<PathBuf>,
    out_yaml: Option<PathBuf>,
    project: Option<String>,
    branch: Option<u64>,
    module: Option<u64>,
    code_module: Option<String>,
    server: Option<String>,
    classes: Vec<String>,
    apis: Vec<String>,
    deletes: Vec<String>,
    dry_run: bool,
    sync: bool,
    format_json: bool,
    list_modules: bool,
    help: bool,
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(a) => a,
        Err((msg, format_json)) => {
            emit_error(&msg, format_json);
            return ExitCode::from(2);
        }
    };
    if args.help {
        print_usage();
        return ExitCode::SUCCESS;
    }

    let sync_mode = !args.classes.is_empty() || !args.apis.is_empty();
    let delete_mode = !args.deletes.is_empty();
    if sync_mode && delete_mode {
        emit_error(
            "--delete 不能与 --class/--api 同时使用，请分开执行",
            args.format_json,
        );
        return ExitCode::from(2);
    }
    if delete_mode {
        return match run_delete_mode(&args) {
            Ok(ok) => {
                if ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(msg) => {
                emit_error(&msg, args.format_json);
                ExitCode::FAILURE
            }
        };
    }
    if sync_mode {
        return match run_sync_mode(&args) {
            Ok(ok) => {
                if ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(msg) => {
                emit_error(&msg, args.format_json);
                ExitCode::FAILURE
            }
        };
    }

    run_legacy_mode(&args)
}

fn parse_args<I: IntoIterator<Item = String>>(iter: I) -> Result<CliArgs, (String, bool)> {
    let raw: Vec<String> = iter.into_iter().collect();
    let format_json = raw
        .windows(2)
        .any(|w| w[0] == "--format" && w[1].eq_ignore_ascii_case("json"))
        || raw
            .iter()
            .any(|a| a.eq_ignore_ascii_case("--format=json"));

    let mut args = CliArgs::default();
    let mut it = raw.into_iter();
    let next_val = |flag: &str, it: &mut std::vec::IntoIter<String>| -> Result<String, (String, bool)> {
        it.next()
            .ok_or_else(|| (format!("参数 {flag} 缺少值"), format_json))
    };
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => args.help = true,
            "--json" => args.out_json = Some(PathBuf::from(next_val("--json", &mut it)?)),
            "--yaml" => args.out_yaml = Some(PathBuf::from(next_val("--yaml", &mut it)?)),
            "--root" => args.root = Some(next_val("--root", &mut it)?),
            "--project" => args.project = Some(next_val("--project", &mut it)?),
            "--branch" => {
                let raw_b = next_val("--branch", &mut it)?;
                args.branch = Some(
                    raw_b
                        .parse::<u64>()
                        .map_err(|_| (format!("无效的 --branch：{raw_b}"), format_json))?,
                );
            }
            "--module" => {
                let raw_m = next_val("--module", &mut it)?;
                args.module = Some(
                    raw_m
                        .parse::<u64>()
                        .map_err(|_| (format!("无效的 --module：{raw_m}"), format_json))?,
                );
            }
            "--code-module" => args.code_module = Some(next_val("--code-module", &mut it)?),
            "--server" => args.server = Some(next_val("--server", &mut it)?),
            "--class" => args.classes.push(next_val("--class", &mut it)?),
            "--api" => args.apis.push(next_val("--api", &mut it)?),
            "--delete" => args.deletes.push(next_val("--delete", &mut it)?),
            "--dry-run" => args.dry_run = true,
            "--sync" => args.sync = true,
            "--modules" => args.list_modules = true,
            "--format" => {
                let fmt = next_val("--format", &mut it)?;
                match fmt.to_ascii_lowercase().as_str() {
                    "json" => args.format_json = true,
                    "text" => args.format_json = false,
                    _ => return Err((format!("不支持的 --format：{fmt}（可选 text/json）"), format_json)),
                }
            }
            other if other.starts_with("--format=") => {
                let fmt = other.trim_start_matches("--format=");
                match fmt.to_ascii_lowercase().as_str() {
                    "json" => args.format_json = true,
                    "text" => args.format_json = false,
                    _ => return Err((format!("不支持的 --format：{fmt}（可选 text/json）"), format_json)),
                }
            }
            other if other.starts_with('-') => {
                return Err((format!("未知参数：{other}"), format_json));
            }
            other => {
                if args.dir.is_none() {
                    args.dir = Some(other.to_string());
                } else {
                    return Err((format!("多余的位置参数：{other}"), format_json));
                }
            }
        }
    }
    Ok(args)
}

fn print_usage() {
    eprintln!(
        "\
用法:
  1) 按 Java 类或单个 API 同步（自动复用 OpenIDEA 插件绑定与钥匙串令牌）:
     apifox-gen --class <ClassName|FQN|Path> [--class ...] [--dry-run] [--format json]
     apifox-gen --api \"POST /path\" [--api ...] [--dry-run] [--format json]
     apifox-gen --api \"ClassName#method\" [--dry-run] [--format json]
     apifox-gen --class <ClassName> --api <method> [--dry-run] [--format json]
     apifox-gen --delete \"METHOD /path\" [--delete ...] [--dry-run] [--format json]
     可选参数: [--root <目录>] [--code-module <模块>] [--server <URL>]
               [--project <ID>] [--branch <ID>] [--module <ID>]
               [--json <输出路径>] [--yaml <输出路径>] [--sync]

  2) 导出/扫描项目（兼容原用法）:
     apifox-gen <项目目录> [--modules] [--code-module <模块>]
                [--json <输出路径>] [--yaml <输出路径>]
                [--project <Apifox项目ID>] [--branch <分支ID>] [--module <模块ID>]

令牌来源（仅实际上传时读取）:
  1. 环境变量 APIFOX_TOKEN
  2. macOS 系统钥匙串（service: {KEYCHAIN_SERVICE}, account: {}）",
        apifox::SECRET_NAME
    );
}

fn emit_error(msg: &str, format_json: bool) {
    if format_json {
        println!("{}", json!({ "ok": false, "error": msg }));
    } else {
        eprintln!("错误：{msg}");
    }
}

fn run_sync_mode(args: &CliArgs) -> Result<bool, String> {
    let selectors: Vec<ApiSelector> = args
        .apis
        .iter()
        .map(|raw| ApiSelector::parse(raw, !args.classes.is_empty()))
        .collect::<Result<Vec<_>, _>>()?;

    let start_dir = args
        .root
        .as_deref()
        .or(args.dir.as_deref())
        .unwrap_or(".");
    let mut cfg: ProjectConfig =
        sync_cli::load_project_config(Path::new(start_dir), sync_cli::openidea_data_dir().as_deref());
    if let Some(server) = &args.server {
        let s = server.trim().trim_end_matches('/').to_string();
        if !s.starts_with("http://") && !s.starts_with("https://") {
            return Err("服务器地址必须以 http:// 或 https:// 开头".into());
        }
        cfg.server = s;
    }

    let root = cfg.root.clone();
    if !root.is_dir() {
        return Err(format!("项目目录不存在：{}", root.display()));
    }

    let all_files = collect_java(&root).map_err(|e| format!("读取目录失败：{e}"))?;
    let mut rel_paths: Vec<String> = Vec::new();
    let mut file_map: HashMap<String, PathBuf> = HashMap::new();
    for path in all_files {
        let rel = rel_of(&root, &path);
        if !sync_cli::is_doc_source(&rel) {
            continue;
        }
        file_map.insert(rel.clone(), path);
        rel_paths.push(rel);
    }
    if rel_paths.is_empty() {
        return Err(format!("{} 下没有可扫描的 .java 文件", root.display()));
    }

    let book = load_rule_book(&root);
    let timeout_ms = sync_cli::http_timeout_ms(&book);

    // Narrow endpoint files before invoking the scanner so monorepos stay fast.
    let mut text_cache: HashMap<String, String> = HashMap::new();
    let mut selected_files: Vec<String> = Vec::new();
    if !args.classes.is_empty() {
        for q in &args.classes {
            let p = sync_cli::resolve_class_path(&rel_paths, q, &root)?;
            if !selected_files.contains(&p) {
                selected_files.push(p);
            }
        }
    } else if !selectors.is_empty()
        && selectors
            .iter()
            .all(|s| matches!(s, ApiSelector::ClassMethod { .. }))
    {
        for sel in &selectors {
            if let ApiSelector::ClassMethod { class, .. } = sel {
                let p = sync_cli::resolve_class_path(&rel_paths, class, &root)?;
                if !selected_files.contains(&p) {
                    selected_files.push(p);
                }
            }
        }
    } else {
        for rel in &rel_paths {
            if let Some(m) = &args.code_module {
                if !apifox_core::in_module(rel, m) {
                    continue;
                }
            }
            if let Some(path) = file_map.get(rel) {
                if let Ok(text) = std::fs::read_to_string(path) {
                    let is_ep = apifox_core::is_endpoint_source(&text);
                    if is_ep {
                        text_cache.insert(rel.clone(), text);
                        selected_files.push(rel.clone());
                    }
                }
            }
        }
        if selected_files.is_empty() {
            return Err("未找到包含接口注解的 Java 类".into());
        }
    }

    if let Some(m) = &args.code_module {
        selected_files.retain(|p| apifox_core::in_module(p, m));
        if selected_files.is_empty() {
            return Err(format!("模块「{m}」下未匹配到目标 Java 类"));
        }
    }

    let scan = apifox_core::scan_modules_scoped_rules(
        &rel_paths,
        |rel| {
            if let Some(t) = text_cache.get(rel) {
                return Some(t.clone());
            }
            let text = file_map.get(rel).and_then(|p| std::fs::read_to_string(p).ok())?;
            text_cache.insert(rel.to_string(), text.clone());
            Some(text)
        },
        &[String::new()],
        &selected_files,
        &book,
    );
    if scan.selection_ignored {
        return Err(format!(
            "目标 Java 类不包含可同步的接口（可能不是 Controller/Feign/JAX-RS 或被 @ignore / 规则忽略）：{}",
            selected_files.join(", ")
        ));
    }

    let mut doc = scan
        .docs
        .into_iter()
        .next()
        .ok_or_else(|| "扫描结果为空".to_string())?;
    let contexts = collect_context_paths(&root);
    for ep in &mut doc.endpoints {
        if let Some(prefix) = sync_cli::context_for(&ep.source, &contexts) {
            prefix_endpoint(ep, &prefix);
        }
    }
    if doc.endpoints.is_empty() {
        return Err(format!(
            "未扫描到可同步的接口（目标文件：{}）",
            selected_files.join(", ")
        ));
    }

    if !selectors.is_empty() {
        let keep = sync_cli::select_by_api_selectors(&doc.endpoints, &selectors, &root)?;
        doc = select_endpoints(&doc, &keep);
    }

    // Write local OpenAPI files if explicitly requested.
    let wrote_files = write_export_files(args, &doc)?;
    let export_only = wrote_files && !args.sync && !args.dry_run;
    if export_only {
        emit_export_only(&root, &doc, args);
        return Ok(true);
    }

    // Resolve bindings: explicit --project overrides plugin storage.
    let (active_bindings, config_source) = if let Some(pid) = &args.project {
        let pid = pid.trim();
        if pid.is_empty() || !pid.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("--project 必须是数字项目 ID：{pid}"));
        }
        let mut b = Binding {
            name: "cli".into(),
            project_id: pid.to_string(),
            branch_id: args.branch,
            module_id: args.module,
            ..Binding::default()
        };
        b.apply_common(&cfg.common);
        (vec![b], "cli".to_string())
    } else {
        (cfg.bindings.clone(), cfg.source.clone())
    };

    if active_bindings.is_empty() {
        return Err(format!(
            "未找到项目 {} 的 Apifox 绑定配置（请先在 OpenIDEA「绑定 Apifox 项目」、或在项目根配置 .apifox-sync.json、或显式传 --project）",
            root.display()
        ));
    }

    let (batches, unbound) = sync_cli::plan_batches(&active_bindings, &doc.endpoints);
    if !unbound.is_empty() {
        let details: Vec<String> = unbound
            .iter()
            .take(10)
            .map(|&i| {
                let ep = &doc.endpoints[i];
                let mod_hint = if ep.module.is_empty() {
                    String::new()
                } else {
                    format!(" [module={}]", ep.module)
                };
                format!("{} {} ({}{mod_hint})", ep.method, ep.path, ep.source)
            })
            .collect();
        return Err(format!(
            "以下接口所属模块尚未绑定 Apifox 项目：{}。请先在 OpenIDEA 中绑定对应模块，或在 .apifox-sync.json 中添加映射",
            details.join("；")
        ));
    }

    let token = if args.dry_run {
        None
    } else {
        Some(read_apifox_token()?)
    };

    let (rule_files, rule_skipped) = book.summary();
    let mut batch_reports: Vec<Value> = Vec::new();
    let mut total_created = 0u64;
    let mut total_updated = 0u64;
    let mut total_ignored = 0u64;
    let mut total_failed = 0u64;
    let mut total_schemas_created = 0u64;
    let mut total_schemas_updated = 0u64;
    let mut all_ok = true;

    for (bi, indices) in batches {
        let binding = &active_bindings[bi];
        let mut batch_doc = select_endpoints(&doc, &indices);
        apifox_core::naming::apply(
            &mut batch_doc,
            apifox_core::naming::Naming::parse(&binding.naming),
        );
        let openapi_json = openapi::render(&batch_doc);
        let opts = binding.to_import_options();
        let req = apifox::import_request(&binding.project_id, &openapi_json, &opts);
        let url = sync_cli::rewrite_server(&req.url, &cfg.server);

        let ep_items: Vec<Value> = batch_doc
            .endpoints
            .iter()
            .map(|ep| {
                json!({
                    "method": ep.method,
                    "path": ep.path,
                    "summary": ep.summary,
                    "operationId": ep.operation_id,
                    "source": ep.source,
                    "folder": ep.folder,
                    "module": ep.module,
                })
            })
            .collect();
        let schemas: Vec<String> = batch_doc.schemas.keys().cloned().collect();

        if args.dry_run {
            batch_reports.push(json!({
                "ok": true,
                "target": binding.to_target_json(),
                "url": url,
                "endpointCount": ep_items.len(),
                "endpoints": ep_items,
                "schemas": schemas,
                "payloadBytes": req.body.len(),
            }));
            continue;
        }

        let tok = token.as_deref().unwrap_or_default();
        let send_res = curl_request("POST", &url, &req.headers, Some(&req.body), tok, timeout_ms)
            .and_then(|(status, raw)| {
                apifox::parse_response(status, &raw).map(|out| (out, raw))
            });

        match send_res {
            Ok((out, raw)) => {
                let nothing = out.created
                    + out.updated
                    + out.ignored
                    + out.failed
                    + out.schemas_created
                    + out.schemas_updated
                    == 0;
                total_created += out.created;
                total_updated += out.updated;
                total_ignored += out.ignored;
                total_failed += out.failed;
                total_schemas_created += out.schemas_created;
                total_schemas_updated += out.schemas_updated;

                let mut warnings: Vec<String> = Vec::new();
                if nothing && out.errors.is_empty() {
                    let snippet: String = raw.chars().take(600).collect();
                    warnings.push(format!(
                        "Apifox 没有新建、更新或忽略任何接口（原始响应：{snippet}）"
                    ));
                }
                let batch_ok = out.failed == 0 && out.errors.is_empty() && warnings.is_empty();
                if !batch_ok {
                    all_ok = false;
                }
                batch_reports.push(json!({
                    "ok": batch_ok,
                    "target": binding.to_target_json(),
                    "endpointCount": ep_items.len(),
                    "endpoints": ep_items,
                    "schemas": schemas,
                    "counters": {
                        "endpointCreated": out.created,
                        "endpointUpdated": out.updated,
                        "endpointIgnored": out.ignored,
                        "endpointFailed": out.failed,
                        "schemaCreated": out.schemas_created,
                        "schemaUpdated": out.schemas_updated,
                    },
                    "errors": out.errors,
                    "warnings": warnings,
                }));
            }
            Err(err) => {
                all_ok = false;
                total_failed += ep_items.len() as u64;
                batch_reports.push(json!({
                    "ok": false,
                    "target": binding.to_target_json(),
                    "endpointCount": ep_items.len(),
                    "endpoints": ep_items,
                    "schemas": schemas,
                    "error": err,
                }));
            }
        }
    }

    if args.format_json {
        let payload = json!({
            "ok": all_ok,
            "dryRun": args.dry_run,
            "root": root.to_string_lossy(),
            "server": cfg.server,
            "configSource": config_source,
            "rules": { "files": rule_files, "skippedScripts": rule_skipped },
            "endpointCount": doc.endpoints.len(),
            "totals": {
                "endpointCreated": total_created,
                "endpointUpdated": total_updated,
                "endpointIgnored": total_ignored,
                "endpointFailed": total_failed,
                "schemaCreated": total_schemas_created,
                "schemaUpdated": total_schemas_updated,
            },
            "batches": batch_reports,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).expect("JSON value is serialisable")
        );
    } else {
        let prefix = if args.dry_run { "预览（dry-run）" } else { "同步完成" };
        println!(
            "{prefix}：{} 个接口（配置来源：{config_source}，服务器：{}）",
            doc.endpoints.len(),
            cfg.server
        );
        if rule_files > 0 {
            println!("规则：{rule_files} 个配置文件，跳过 {rule_skipped} 条脚本规则（groovy/js）");
        }
        for b in &batch_reports {
            let t = &b["target"];
            println!(
                "\n[{}] -> 项目 {} ({}) / {} / {} / {} | 覆盖策略={}/{} | 更新目录={}",
                t["binding"].as_str().unwrap_or(""),
                t["projectId"].as_str().unwrap_or(""),
                t["projectName"].as_str().unwrap_or(""),
                t["branchName"].as_str().unwrap_or(""),
                t["moduleName"].as_str().unwrap_or(""),
                t["endpointFolderName"].as_str().unwrap_or(""),
                t["endpointMode"].as_str().unwrap_or(""),
                t["schemaMode"].as_str().unwrap_or(""),
                t["updateFolder"].as_bool().unwrap_or(false),
            );
            if let Some(eps) = b["endpoints"].as_array() {
                for ep in eps {
                    println!(
                        "  {:<7} {:<40} {}",
                        ep["method"].as_str().unwrap_or(""),
                        ep["path"].as_str().unwrap_or(""),
                        ep["summary"].as_str().unwrap_or(""),
                    );
                }
            }
            if args.dry_run {
                println!("  POST {} ({} 字节)", b["url"].as_str().unwrap_or(""), b["payloadBytes"]);
            } else if let Some(err) = b.get("error").and_then(Value::as_str) {
                println!("  失败：{err}");
            } else if let Some(c) = b.get("counters") {
                println!(
                    "  结果：新建 {}，更新 {}，忽略 {}，失败 {}；数据模型新建 {}，更新 {}",
                    c["endpointCreated"],
                    c["endpointUpdated"],
                    c["endpointIgnored"],
                    c["endpointFailed"],
                    c["schemaCreated"],
                    c["schemaUpdated"],
                );
                if let Some(errs) = b["errors"].as_array() {
                    for e in errs {
                        if let Some(s) = e.as_str() {
                            println!("  错误：{s}");
                        }
                    }
                }
                if let Some(warns) = b["warnings"].as_array() {
                    for w in warns {
                        if let Some(s) = w.as_str() {
                            println!("  警告：{s}");
                        }
                    }
                }
            }
        }
    }

    Ok(all_ok)
}

fn run_delete_mode(args: &CliArgs) -> Result<bool, String> {
    let targets: Vec<(String, String)> = args
        .deletes
        .iter()
        .map(|raw| sync_cli::parse_delete_target(raw))
        .collect::<Result<Vec<_>, _>>()?;

    let start_dir = args
        .root
        .as_deref()
        .or(args.dir.as_deref())
        .unwrap_or(".");
    let mut cfg: ProjectConfig =
        sync_cli::load_project_config(Path::new(start_dir), sync_cli::openidea_data_dir().as_deref());
    if let Some(server) = &args.server {
        let s = server.trim().trim_end_matches('/').to_string();
        if !s.starts_with("http://") && !s.starts_with("https://") {
            return Err("服务器地址必须以 http:// 或 https:// 开头".into());
        }
        cfg.server = s;
    }

    let (target_binding, config_source) = if let Some(pid) = &args.project {
        let pid = pid.trim();
        if pid.is_empty() || !pid.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("--project 必须是数字项目 ID：{pid}"));
        }
        let mut b = Binding {
            name: "cli".into(),
            project_id: pid.to_string(),
            branch_id: args.branch,
            module_id: args.module,
            ..Binding::default()
        };
        b.apply_common(&cfg.common);
        (b, "cli".to_string())
    } else {
        (
            sync_cli::resolve_delete_binding(&cfg.bindings, args.code_module.as_deref())?,
            cfg.source.clone(),
        )
    };

    let book = load_rule_book(&cfg.root);
    let timeout_ms = sync_cli::http_timeout_ms(&book);
    let token = read_apifox_token()?;
    let remote = fetch_all_remote_endpoints(
        &cfg.server,
        &target_binding.project_id,
        target_binding.branch_id,
        &token,
        timeout_ms,
    )?;

    let mut results: Vec<Value> = Vec::new();
    let mut all_ok = true;
    let mut deleted_count = 0u64;

    for (method, path) in &targets {
        let matches = sync_cli::match_remote_endpoints(&remote, method, path, target_binding.module_id);
        match matches.len() {
            0 => {
                all_ok = false;
                results.push(json!({
                    "ok": false,
                    "method": method,
                    "path": path,
                    "error": format!("远端未找到匹配接口：{method} {path}"),
                }));
            }
            1 => {
                let ep = matches[0];
                if args.dry_run {
                    results.push(json!({
                        "ok": true,
                        "wouldDelete": true,
                        "id": ep.id,
                        "name": ep.name,
                        "method": ep.method,
                        "path": ep.path,
                        "status": ep.status,
                        "folderId": ep.folder_id,
                        "moduleId": ep.module_id,
                    }));
                    continue;
                }
                let req = apifox::delete_endpoint_request(
                    &target_binding.project_id,
                    ep.id,
                    target_binding.branch_id,
                );
                let url = sync_cli::rewrite_server(&req.url, &cfg.server);
                match curl_request(req.method, &url, &req.headers, None, &token, timeout_ms)
                    .and_then(|(status, raw)| apifox::parse_delete_response(status, &raw))
                {
                    Ok(()) => {
                        deleted_count += 1;
                        results.push(json!({
                            "ok": true,
                            "deleted": true,
                            "id": ep.id,
                            "name": ep.name,
                            "method": ep.method,
                            "path": ep.path,
                            "folderId": ep.folder_id,
                            "moduleId": ep.module_id,
                        }));
                    }
                    Err(err) => {
                        all_ok = false;
                        results.push(json!({
                            "ok": false,
                            "id": ep.id,
                            "method": ep.method,
                            "path": ep.path,
                            "error": err,
                        }));
                    }
                }
            }
            _ => {
                all_ok = false;
                let candidates: Vec<String> = matches
                    .iter()
                    .map(|e| {
                        format!(
                            "id={} {} {} ({}, folderId={}, moduleId={:?})",
                            e.id, e.method, e.path, e.name, e.folder_id, e.module_id
                        )
                    })
                    .collect();
                results.push(json!({
                    "ok": false,
                    "method": method,
                    "path": path,
                    "error": format!("远端匹配到多个接口，已停止删除：{}", candidates.join("；")),
                }));
            }
        }
    }

    if args.format_json {
        let payload = json!({
            "ok": all_ok,
            "mode": "delete",
            "dryRun": args.dry_run,
            "root": cfg.root.to_string_lossy(),
            "server": cfg.server,
            "configSource": config_source,
            "target": target_binding.to_target_json(),
            "remoteScanned": remote.len(),
            "deletedCount": deleted_count,
            "results": results,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).expect("JSON value is serialisable")
        );
    } else {
        let prefix = if args.dry_run { "删除预览（dry-run）" } else { "删除完成" };
        println!(
            "{prefix}：项目 {} ({}) / {} / {}（配置来源：{config_source}，远端共 {} 个接口）",
            target_binding.project_id,
            target_binding.project_name,
            target_binding.branch_label(),
            target_binding.module_label(),
            remote.len()
        );
        for item in &results {
            if item["ok"].as_bool() == Some(true) {
                let action = if args.dry_run { "将删除" } else { "已删除" };
                println!(
                    "  {action} id={} {:<7} {:<40} {}",
                    item["id"],
                    item["method"].as_str().unwrap_or(""),
                    item["path"].as_str().unwrap_or(""),
                    item["name"].as_str().unwrap_or(""),
                );
            } else {
                println!("  失败：{}", item["error"].as_str().unwrap_or(""));
            }
        }
    }
    Ok(all_ok)
}

fn fetch_all_remote_endpoints(
    server: &str,
    project_id: &str,
    branch_id: Option<u64>,
    token: &str,
    timeout_ms: u32,
) -> Result<Vec<apifox::RemoteEndpoint>, String> {
    const PER_PAGE: u64 = 100;
    let mut all: Vec<apifox::RemoteEndpoint> = Vec::new();
    let mut visited = std::collections::HashSet::new();
    let mut page = 1u64;
    loop {
        if !visited.insert(page) {
            return Err("远端接口列表分页出现循环，已中止".into());
        }
        let call = apifox::endpoints_request(project_id, branch_id, page, PER_PAGE);
        let url = sync_cli::rewrite_server(&call.url, server);
        let (status, raw) = curl_request(call.method, &url, &call.headers, None, token, timeout_ms)?;
        let parsed = apifox::parse_endpoints_page(status, &raw)?;
        let count = parsed.items.len() as u64;
        all.extend(parsed.items);
        if parsed.has_meta {
            match parsed.next_page {
                Some(next) => page = next,
                None => break,
            }
        } else if count < PER_PAGE {
            break;
        } else {
            page += 1;
        }
    }
    Ok(all)
}

fn write_export_files(args: &CliArgs, doc: &apifox_core::model::ApiDoc) -> Result<bool, String> {
    if args.out_json.is_none() && args.out_yaml.is_none() {
        return Ok(false);
    }
    let json_text = openapi::render(doc);
    if let Some(path) = &args.out_json {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::write(path, &json_text)
            .map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    }
    if let Some(path) = &args.out_yaml {
        let value: Value = serde_json::from_str(&json_text).expect("render 输出是 JSON");
        let yaml_text = apifox_core::yaml::to_yaml(&value);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::write(path, &yaml_text)
            .map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    }
    Ok(true)
}

fn emit_export_only(root: &Path, doc: &apifox_core::model::ApiDoc, args: &CliArgs) {
    if args.format_json {
        let payload = json!({
            "ok": true,
            "exported": true,
            "root": root.to_string_lossy(),
            "endpointCount": doc.endpoints.len(),
            "schemas": doc.schemas.keys().cloned().collect::<Vec<_>>(),
            "jsonFile": args.out_json.as_ref().map(|p| p.to_string_lossy().to_string()),
            "yamlFile": args.out_yaml.as_ref().map(|p| p.to_string_lossy().to_string()),
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).expect("JSON value is serialisable")
        );
    } else {
        println!("已导出 {} 个接口：", doc.endpoints.len());
        for ep in &doc.endpoints {
            println!("  {:<7} {:<40} {}", ep.method, ep.path, ep.summary);
        }
        if let Some(p) = &args.out_json {
            println!("已写入 {}", p.display());
        }
        if let Some(p) = &args.out_yaml {
            println!("已写入 {}", p.display());
        }
    }
}

fn read_apifox_token() -> Result<String, String> {
    if let Ok(raw) = std::env::var("APIFOX_TOKEN") {
        let token = sync_cli::normalize_token(&raw);
        if !token.is_empty() {
            return Ok(token);
        }
    }
    #[cfg(target_os = "macos")]
    {
        let output = Command::new("security")
            .args([
                "find-generic-password",
                "-w",
                "-s",
                KEYCHAIN_SERVICE,
                "-a",
                apifox::SECRET_NAME,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("无法调用 macOS security 读取钥匙串：{e}"))?;
        if output.status.success() {
            let raw = String::from_utf8(output.stdout)
                .map_err(|_| "钥匙串中的令牌不是有效的 UTF-8 文本".to_string())?;
            let token = sync_cli::normalize_token(&raw);
            if !token.is_empty() {
                return Ok(token);
            }
        }
        return Err("未找到 Apifox 访问令牌：请先在 OpenIDEA 设置中保存令牌，或设置环境变量 APIFOX_TOKEN".into());
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("未找到 Apifox 访问令牌：请设置环境变量 APIFOX_TOKEN".into())
    }
}

struct TempBodyFile {
    path: PathBuf,
}

impl TempBodyFile {
    fn create(content: &str) -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "apifox_gen_body_{}_{nanos}.json",
            std::process::id()
        ));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&path)
            .map_err(|e| format!("创建临时请求体文件失败：{e}"))?;
        file.write_all(content.as_bytes())
            .map_err(|e| format!("写入临时请求体文件失败：{e}"))?;
        Ok(Self { path })
    }
}

impl Drop for TempBodyFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn curl_request(
    method: &str,
    url: &str,
    headers: &[(String, String)],
    body: Option<&str>,
    token: &str,
    timeout_ms: u32,
) -> Result<(u16, String), String> {
    let config = sync_cli::curl_config_text(url, headers, token)?;
    let tmp = match body {
        Some(content) => Some(TempBodyFile::create(content)?),
        None => None,
    };
    let timeout_secs = (timeout_ms.max(1_000).saturating_add(999) / 1_000).max(1);
    let data_arg = tmp.as_ref().map(|t| format!("@{}", t.path.display()));

    let mut cmd = Command::new("curl");
    cmd.args([
        "--silent",
        "--show-error",
        "--request",
        method,
        "--max-time",
        &timeout_secs.to_string(),
        "--write-out",
        "\n%{http_code}",
        "--config",
        "-",
    ]);
    if let Some(arg) = &data_arg {
        cmd.args(["--data-binary", arg]);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法启动 curl：{e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(config.as_bytes())
            .map_err(|e| format!("写入 curl 请求头失败：{e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("等待 curl 响应失败：{e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr.trim();
        return Err(if msg.is_empty() {
            format!("curl 请求失败（退出码 {:?}）", output.status.code())
        } else {
            format!("curl 请求失败：{msg}")
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    sync_cli::parse_curl_output(&stdout)
}

fn load_rule_book(root: &Path) -> apifox_core::rules::RuleBook {
    let mut configs: Vec<(String, String)> = Vec::new();
    for name in apifox_core::rules::CONFIG_FILES {
        for path in collect_named(root, name) {
            let rel = rel_of(root, &path);
            if !sync_cli::is_doc_source(&rel) {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path) {
                configs.push((rel, text));
            }
        }
    }
    apifox_core::rules::RuleBook::load(&configs, |rel| std::fs::read_to_string(root.join(rel)).ok())
}

fn collect_context_paths(root: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for name in [
        "application.properties",
        "application.yml",
        "application.yaml",
        "bootstrap.properties",
        "bootstrap.yml",
        "bootstrap.yaml",
    ] {
        for path in collect_named(root, name) {
            let rel = rel_of(root, &path);
            if !sync_cli::is_doc_source(&rel) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Some(prefix) = sync_cli::read_context(&text) else {
                continue;
            };
            let dir = rel
                .rsplit_once('/')
                .map(|(d, _)| d.to_string())
                .unwrap_or_default();
            if !out.iter().any(|(d, _)| d == &dir) {
                out.push((dir, prefix));
            }
        }
    }
    out
}

fn rel_of(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().replace('\\', "/"))
}

fn run_legacy_mode(args: &CliArgs) -> ExitCode {
    let Some(root) = args.dir.as_deref() else {
        print_usage();
        return ExitCode::from(2);
    };

    if args.list_modules {
        let root_path = Path::new(root);
        let mut build: Vec<(String, String)> = Vec::new();
        for name in ["pom.xml", "settings.gradle", "settings.gradle.kts"] {
            for path in collect_named(root_path, name) {
                let rel = path
                    .strip_prefix(root_path)
                    .map(|p| {
                        p.components()
                            .map(|c| c.as_os_str().to_string_lossy().to_string())
                            .collect::<Vec<_>>()
                            .join("/")
                    })
                    .unwrap_or_default();
                if let Ok(text) = std::fs::read_to_string(&path) {
                    build.push((rel, text));
                }
            }
        }
        let modules = apifox_core::project::detect_modules(&build);
        println!("检测到 {} 个模块：", modules.len());
        for m in modules {
            println!(
                "  {}  ->  {}",
                m.name,
                if m.path.is_empty() { "（根）" } else { m.path.as_str() }
            );
        }
        return ExitCode::SUCCESS;
    }

    let files = match collect_java(Path::new(root)) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("读取目录失败: {e}");
            return ExitCode::FAILURE;
        }
    };
    if files.is_empty() {
        eprintln!("{root} 下没有 .java 文件");
        return ExitCode::FAILURE;
    }
    let mut sources = Vec::with_capacity(files.len());
    for f in &files {
        match std::fs::read_to_string(f) {
            Ok(s) => sources.push(s),
            Err(e) => eprintln!("跳过 {}: {e}", f.display()),
        }
    }

    let root_path = Path::new(root);
    let book = load_rule_book(root_path);
    if !book.is_empty() {
        let (count, skipped) = book.summary();
        println!("规则：{count} 个配置文件，跳过 {skipped} 条脚本规则（groovy/js）");
    }
    let paths: Vec<String> = files.iter().map(|f| rel_of(root_path, f)).collect();
    let texts: HashMap<String, String> =
        paths.iter().cloned().zip(sources.iter().cloned()).collect();
    let scope = args.code_module.clone().unwrap_or_default();
    let mut doc = apifox_core::scan_modules_scoped_rules(
        &paths,
        |rel| texts.get(rel).cloned(),
        std::slice::from_ref(&scope),
        &[],
        &book,
    )
    .docs
    .into_iter()
    .next()
    .expect("one document per module");
    let contexts = collect_context_paths(root_path);
    for ep in &mut doc.endpoints {
        if let Some(prefix) = sync_cli::context_for(&ep.source, &contexts) {
            prefix_endpoint(ep, &prefix);
        }
    }
    if doc.endpoints.is_empty() {
        eprintln!("扫描了 {} 个 Java 文件，未找到 Spring Controller", sources.len());
        return ExitCode::FAILURE;
    }
    println!(
        "扫描 {} 个 Java 文件，得到 {} 个接口：",
        sources.len(),
        doc.endpoints.len()
    );
    for ep in &doc.endpoints {
        let module = if ep.module.is_empty() {
            String::new()
        } else {
            format!("  [module={}]", ep.module)
        };
        let folder = ep
            .folder
            .as_deref()
            .map(|f| format!("  [folder={f}]"))
            .unwrap_or_default();
        println!("  {:<7} {:<40} {}{module}{folder}", ep.method, ep.path, ep.summary);
    }
    println!(
        "数据模型 {} 个：{}",
        doc.schemas.len(),
        doc.schemas.keys().cloned().collect::<Vec<_>>().join(", ")
    );

    let json = openapi::render(&doc);
    match &args.out_json {
        Some(path) => {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(e) = std::fs::write(path, &json) {
                eprintln!("写入 {} 失败: {e}", path.display());
                return ExitCode::FAILURE;
            }
            println!("已写入 {}", path.display());
        }
        None => println!("\n{json}"),
    }
    if let Some(path) = &args.out_yaml {
        let value: Value = serde_json::from_str(&json).expect("render 输出是 JSON");
        let yaml = apifox_core::yaml::to_yaml(&value);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(path, &yaml) {
            eprintln!("写入 {} 失败: {e}", path.display());
            return ExitCode::FAILURE;
        }
        println!("已写入 {}", path.display());
    }

    if let Some(id) = &args.project {
        let opts = apifox::ImportOptions {
            branch_id: args.branch,
            module_id: args.module,
            ..apifox::ImportOptions::default()
        };
        let req = apifox::import_request(id, &json, &opts);
        println!("\n将请求 POST {}", req.url);
        for (k, v) in &req.headers {
            println!("  {k}: {v}");
        }
        println!("  body: {} 字节", req.body.len());
        if let Some(b) = args.branch {
            println!("  目标分支 ID: {b}");
        }
        if let Some(m) = args.module {
            println!("  目标模块 ID: {m}");
        }
    }
    ExitCode::SUCCESS
}

fn collect_named(root: &Path, file_name: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if matches!(name, "target" | "build" | ".git" | "node_modules" | ".idea" | "out") {
                    continue;
                }
                stack.push(path);
            } else if path.file_name().and_then(|n| n.to_str()) == Some(file_name) {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn collect_java(root: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if matches!(name, "target" | "build" | ".git" | "node_modules" | ".idea" | "out") {
                    continue;
                }
                stack.push(path);
            } else if path.extension().and_then(|e| e.to_str()) == Some("java") {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}
