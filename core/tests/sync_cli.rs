//! Integration tests for class / single-API filtering with Apifox Helper rules
//! and `context-path` applied.

use std::collections::HashMap;
use std::path::Path;

use apifox_core::rules::RuleBook;
use apifox_core::sync_cli::{
    self, ApiSelector, Binding,
};
use apifox_core::{prefix_endpoint, scan_modules_scoped_rules, select_endpoints};

#[test]
fn class_and_single_api_selection_respects_rules_and_prefix() {
    let files: Vec<(String, String)> = vec![
        (
            "smart-new-pai/src/main/java/com/smart/duty/DutyController.java".into(),
            r#"
package com.smart.duty;
/**
 * 值班排班
 * @module 值班
 */
@RestController
@RequestMapping("/duty")
public class DutyController {
    /** 分页查询值班 */
    @PostMapping("/page")
    public R<DutyVO> page(@RequestBody DutyQuery query) { return null; }

    /** 删除值班 */
    @PostMapping("/delete")
    public void delete(@RequestBody IdsModel ids) {}
}
"#
            .into(),
        ),
        (
            "smart-new-pai/src/main/java/com/smart/duty/DutyVO.java".into(),
            "package com.smart.duty;\npublic class DutyVO { private String name; }\n".into(),
        ),
        (
            "smart-new-pai/src/main/java/com/smart/duty/DutyQuery.java".into(),
            "package com.smart.duty;\npublic class DutyQuery { private String keyword; }\n".into(),
        ),
        (
            "smart-new-pai/src/main/java/com/smart/duty/IdsModel.java".into(),
            "package com.smart.duty;\npublic class IdsModel { private String ids; }\n".into(),
        ),
    ];
    let configs = vec![(
        "smart-new-pai/.apifox-helper.properties".into(),
        "module=#module\nclass.prefix.path=pai\n".into(),
    )];
    let book = RuleBook::load(&configs, |_| None);
    let paths: Vec<String> = files.iter().map(|(p, _)| p.clone()).collect();
    let map: HashMap<String, String> = files.into_iter().collect();

    let target = sync_cli::resolve_class_path(&paths, "DutyController", Path::new("/repo")).unwrap();
    let scan = scan_modules_scoped_rules(
        &paths,
        |rel| map.get(rel).cloned(),
        &[String::new()],
        &[target],
        &book,
    );
    assert!(!scan.selection_ignored);
    let mut doc = scan.docs.into_iter().next().unwrap();
    assert_eq!(doc.endpoints.len(), 2);

    // `class.prefix.path=pai` already prefixed the paths, so context-path must not double-prefix.
    let contexts = vec![("smart-new-pai/src/main/resources".into(), "/ignored".into())];
    for ep in &mut doc.endpoints {
        if let Some(p) = sync_cli::context_for(&ep.source, &contexts) {
            prefix_endpoint(ep, &p);
        }
    }
    assert_eq!(doc.endpoints[0].path, "/pai/duty/delete");
    assert_eq!(doc.endpoints[1].path, "/pai/duty/page");

    let sel = ApiSelector::parse("POST /pai/duty/page", false).unwrap();
    let keep = sync_cli::select_by_api_selectors(&doc.endpoints, &[sel], Path::new("/repo")).unwrap();
    let single = select_endpoints(&doc, &keep);
    assert_eq!(single.endpoints.len(), 1);
    assert_eq!(single.endpoints[0].operation_id, "dutyController_page");
    assert!(single.schemas.contains_key("DutyVO"));
    assert!(single.schemas.contains_key("DutyQuery"));
    assert!(!single.schemas.contains_key("IdsModel"));

    let bindings = vec![Binding {
        name: "pai".into(),
        path: "smart-new-pai".into(),
        project_id: "9175119".into(),
        ..Binding::default()
    }];
    let (batches, unbound) = sync_cli::plan_batches(&bindings, &single.endpoints);
    assert!(unbound.is_empty());
    assert_eq!(batches.len(), 1);
}
