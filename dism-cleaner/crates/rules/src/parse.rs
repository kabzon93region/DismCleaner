//! Parser for `Data.xml` (both rule formats V1 and V2).

use roxmltree::Node;

use crate::lang::Lang;
use crate::model::*;

pub fn parse_ruleset(xml: &str, lang: &Lang) -> Result<RuleSet, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("XML: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "Data" {
        return Err(format!(
            "expected root <Data>, found <{}>",
            root.tag_name().name()
        ));
    }

    let mut set = RuleSet::default();
    for coll in root.children().filter(|n| n.is_element()) {
        match coll.tag_name().name() {
            "CleanCollection4" | "CleanCollection3" | "CleanCollection2" | "CleanCollection" => {
                set.cleanup = parse_cleanup(coll, lang);
            }
            "DefaultFilterList" => {
                for it in coll.children().filter(|n| n.is_element()) {
                    if let Some(t) = it.text() {
                        let t = t.trim();
                        if !t.is_empty() {
                            set.protect.push(t.to_string());
                        }
                    }
                }
            }
            "SystemOptimization" => {
                set.optimizations = parse_optimizations(coll, lang);
            }
            "WSUS" => {
                for w in coll
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() == "Warning")
                {
                    let id = w.attribute("ID").unwrap_or("").trim().to_string();
                    let kind = w.attribute("Type").map(|s| s.trim().to_string());
                    let mut text = None;
                    for tag in ["ru", "en", "zh-Hans"] {
                        if let Some(node) = w
                            .children()
                            .find(|n| n.is_element() && n.tag_name().name() == tag)
                        {
                            if let Some(t) = node.text() {
                                text = Some(t.trim().to_string());
                                break;
                            }
                        }
                    }
                    set.wsus.push(WsusEntry { id, kind, text });
                }
            }
            _ => {}
        }
    }
    Ok(set)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
}

fn child_text(node: Node, name: &str) -> Option<String> {
    child(node, name)
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// Translate a raw rule string: strip one leading `#`, then look it up.
fn tr(raw: &str, lang: &Lang) -> String {
    let key = raw.trim();
    let key = key.strip_prefix('#').unwrap_or(key);
    lang.tr(key)
}

/// `<SystemOptimization>`: groups of settings for the "Оптимизация" tab.
fn parse_optimizations(coll: Node, lang: &Lang) -> Vec<OptGroup> {
    let mut groups = Vec::new();
    for g in coll
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "Group")
    {
        let name_key = g.attribute("Name").unwrap_or("").trim().to_string();
        let mut items = Vec::new();
        for it in g
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "Item")
        {
            let raw = it.attribute("Name").unwrap_or("").trim().to_string();
            let kind = match it.attribute("Type").unwrap_or("").trim() {
                t if t.eq_ignore_ascii_case("Combo") => OptKind::Combo,
                t if t.eq_ignore_ascii_case("CheckBox") => OptKind::CheckBox,
                _ => OptKind::CheckBox,
            };
            let applicable = child(it, "Applicable").map(parse_applicable);
            let current = child(it, "Current")
                .map(|n| parse_opt_set(n, lang))
                .unwrap_or_default();
            let default = child(it, "Default").map(|n| parse_opt_set(n, lang));
            items.push(OptItem {
                name_key: raw.clone(),
                name: tr(&raw, lang),
                kind,
                applicable,
                current,
                default,
            });
        }
        if !items.is_empty() {
            groups.push(OptGroup {
                name_key,
                name: tr(&g.attribute("Name").unwrap_or(""), lang),
                items,
            });
        }
    }
    groups
}

/// One `<Current>` or `<Default>` block.
fn parse_opt_set(node: Node, lang: &Lang) -> OptSet {
    let mut set = OptSet::default();
    if let Some(state) = child(node, "State") {
        // `<State><Applicable>…</Applicable></State>`
        set.state = child(state, "Applicable").map(parse_applicable);
    }
    if let Some(t) = child(node, "True") {
        set.on = parse_activate(&t);
    }
    if let Some(f) = child(node, "False") {
        set.off = parse_activate(&f);
    }
    for d in node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "Dropdown")
    {
        let name = d
            .attribute("Name")
            .map(|s| tr(s, lang))
            .unwrap_or_default();
        set.options.push(OptOption {
            name,
            applicable: child(d, "Applicable").map(parse_applicable),
            actions: parse_activate(&d),
        });
    }
    set
}

/// Actions of an `<Activate>` block that sits directly under `node`.
fn parse_activate(node: &Node) -> Vec<Action> {
    let Some(act) = child(*node, "Activate") else {
        return Vec::new();
    };
    act.children()
        .filter(|n| n.is_element())
        .map(parse_action)
        .collect()
}
fn parse_cleanup(coll: Node, lang: &Lang) -> Vec<CleanItem> {
    let mut out = Vec::new();
    for item in coll
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "Item")
    {
        let raw_name = item.attribute("Name").unwrap_or("").to_string();
        if raw_name.trim().is_empty() {
            continue;
        }
        let level = item
            .attribute("Level")
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(2)
            .min(3);

        let group_key_raw = child_text(item, "Group").unwrap_or_else(|| "其他".to_string());
        let group_key = group_key_raw
            .trim_start_matches('#')
            .trim()
            .to_string();

        let mut scans: Vec<Scan> = Vec::new();
        for sc in item
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "Scan")
        {
            scans.push(parse_scan(sc, lang));
        }
        if scans.is_empty() {
            if let Some(coll2) = child(item, "ScanCollection") {
                for sc in coll2
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() == "Scan")
                {
                    scans.push(parse_scan(sc, lang));
                }
            }
        }

        // A group may also be declared on the Scan level; prefer the item one
        // but fall back to the first scan that specifies a group.
        let group_key = if group_key.is_empty() {
            scans
                .iter()
                .filter_map(|s| s.group_hint())
                .next()
                .unwrap_or_else(|| "其他".to_string())
        } else {
            group_key
        };

        out.push(CleanItem {
            name_key: raw_name.trim_start_matches('#').to_string(),
            name: tr(&raw_name, lang),
            level,
            description: child_text(item, "Description").map(|d| tr(&d, lang)),
            group: lang.group(&group_key),
            group_key,
            scans,
        });
    }
    out
}

fn parse_scan(node: Node, lang: &Lang) -> Scan {
    let work = node
        .attribute("Work")
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(1)
        .max(1);

    let mut rescan = false;
    let mut restart = None;
    let mut actions = Vec::new();
    if let Some(act) = child(node, "Activate") {
        rescan = act
            .attribute("Rescan")
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
            .unwrap_or(false);
        restart = act.attribute("Restart").map(|s| s.trim().to_string());
        for a in act.children().filter(|n| n.is_element()) {
            actions.push(parse_action(a));
        }
    }

    let group = child_text(node, "Group");
    Scan {
        work,
        name: child_text(node, "Name").map(|s| tr(&s, lang)),
        description: child_text(node, "Description").map(|s| tr(&s, lang)),
        warning: child_text(node, "Warning").map(|s| tr(&s, lang)),
        applicable: child(node, "Applicable").map(parse_applicable),
        rescan,
        restart,
        actions,
        group_raw: group,
    }
}

impl Scan {
    fn group_hint(&self) -> Option<String> {
        self.group_raw
            .as_ref()
            .map(|g| g.trim_start_matches('#').trim().to_string())
            .filter(|g| !g.is_empty())
    }
}

fn parse_applicable(node: Node) -> Cond {
    let mut children: Vec<Cond> = node
        .children()
        .filter(|n| n.is_element())
        .map(parse_cond)
        .collect();
    match children.len() {
        0 => Cond::True,
        1 => children.pop().unwrap(),
        _ => Cond::And(children),
    }
}

fn parse_cond(node: Node) -> Cond {
    let text = node.text().unwrap_or("").trim();
    match node.tag_name().name() {
        "True" => Cond::True,
        "False" => Cond::False,
        "OSVersion" => {
            let cmp = node
                .attribute("Compare")
                .and_then(Cmp::parse)
                .unwrap_or(Cmp::Ge);
            Cond::OsVersion(cmp, Ver::parse(text))
        }
        "ImageFlags" => Cond::ImageFlags(text.parse().unwrap_or(0)),
        "Arch" => Cond::Arch(text.parse().unwrap_or(0)),
        "RegExist" => Cond::RegExist {
            key: node.attribute("Key").unwrap_or("").to_string(),
            value: node.attribute("Value").map(|s| s.to_string()),
            ty: node.attribute("Type").map(|s| s.to_string()),
            data: node.attribute("Data").map(|s| s.to_string()),
        },
        "FileExist" => {
            let path = if !text.is_empty() {
                text.to_string()
            } else {
                node.attribute("Path")
                    .or_else(|| node.attribute("FilePath"))
                    .unwrap_or("")
                    .to_string()
            };
            Cond::FileExist(path)
        }
        "FileVersion" => Cond::FileVersion {
            path: node
                .attribute("FilePath")
                .or_else(|| node.attribute("Path"))
                .unwrap_or("")
                .to_string(),
            cmp: node
                .attribute("Compare")
                .and_then(Cmp::parse)
                .unwrap_or(Cmp::Ge),
            ver: Ver::parse(text),
        },
        "QueryServiceStart" => Cond::QueryServiceStart {
            name: node.attribute("Name").unwrap_or("").to_string(),
            ty: node.attribute("Type").and_then(|s| s.trim().parse().ok()),
        },
        "And" | "Or" => {
            let items: Vec<Cond> = node
                .children()
                .filter(|n| n.is_element())
                .map(parse_cond)
                .collect();
            if node.tag_name().name() == "And" {
                Cond::And(items)
            } else {
                Cond::Or(items)
            }
        }
        "Not" => Cond::Not(Box::new(
            node.children()
                .find(|n| n.is_element())
                .map(parse_cond)
                .unwrap_or(Cond::True),
        )),
        other => Cond::Unknown(other.to_string()),
    }
}

fn parse_action(node: Node) -> Action {
    let attr = |k: &str| node.attribute(k).map(|s| s.trim().to_string());
    match node.tag_name().name() {
        "General" => Action::General {
            root: attr("RootPath").unwrap_or_default(),
            flags: GeneralFlags::parse(node.attribute("Flags")),
            queries: node
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "Query")
                .filter_map(|n| n.text().map(|t| t.trim().to_string()))
                .filter(|t| !t.is_empty())
                .collect(),
            excluded: node
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "Excluded")
                .filter_map(|n| n.text().map(|t| t.trim().to_string()))
                .filter(|t| !t.is_empty())
                .collect(),
        },
        "RegWrite" => Action::RegWrite {
            key: attr("Key").unwrap_or_default(),
            ty: attr("Type"),
            value: attr("Value"),
            data: attr("Data"),
            op: RegOp::parse(node.attribute("Operator")),
            default: attr("Default"),
            wow64: truthy(node.attribute("Wow64")),
        },
        "RegDelete" => Action::RegDelete {
            key: attr("Key").unwrap_or_default(),
            value: attr("Value"),
            wow64: truthy(node.attribute("Wow64")),
        },
        "RegMove" => Action::RegMove {
            key: attr("Key").unwrap_or_default(),
            new_key: attr("NewKey").unwrap_or_default(),
            value: attr("Value"),
            new_value: attr("NewValue"),
            wow64: truthy(node.attribute("Wow64")),
        },
        "ExplorerNotify" => {
            let kind = match node
                .attribute("Type")
                .unwrap_or("Custom")
                .trim()
                .to_ascii_lowercase()
                .as_str()
            {
                "assocchanged" => NotifyKind::AssocChanged,
                "cmd" => NotifyKind::Cmd,
                _ => NotifyKind::Custom,
            };
            Action::Notify(Notify {
                kind,
                is_async: truthy(node.attribute("Async")),
                cmd: attr("Cmd"),
                msg: node.attribute("msg").and_then(|s| u32::from_str_radix(s.trim(), 16).ok()),
                wparam: node.attribute("wParam").and_then(parse_int_token),
                lparam: node.attribute("lParam").and_then(parse_int_token),
                explorer_only: truthy(node.attribute("Explorer")),
            })
        }
        "SetServiceStart" => Action::SetServiceStart {
            name: attr("Name").unwrap_or_default(),
            ty: node
                .attribute("Type")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(3),
        },
        "Custom" => Action::Custom {
            proc_name: attr("ProcName").unwrap_or_default(),
            flags: attr("Flags"),
        },
        other => Action::Unsupported {
            tag: other.to_string(),
        },
    }
}

/// `#FF` is hex, bare digits are decimal, `NULL` is zero.
fn parse_int_token(raw: &str) -> Option<isize> {
    let s = raw.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("null") {
        return Some(0);
    }
    if let Some(hex) = s.strip_prefix('#') {
        return isize::from_str_radix(hex, 16).ok();
    }
    // Documented `msg` values are hex, but wParam/lParam may be decimal.
    s.parse::<isize>()
        .ok()
        .or_else(|| isize::from_str_radix(s, 16).ok())
}

fn truthy(v: Option<&str>) -> bool {
    matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("true") | Some("1") | Some("yes")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"
<Data>
  <CleanCollection4>
    <Item Name="#被取代的WinSxS组件" Level="2">
      <Description>#清理被取代的组件</Description>
      <Group>#过期文件</Group>
      <ScanCollection>
        <Scan Work="15">
          <Applicable><OSVersion Compare="&lt;">10.0</OSVersion></Applicable>
          <Warning>#无法卸载更新</Warning>
          <Activate><Custom ProcName="DismComponentCleanup" Flags="#1"/></Activate>
        </Scan>
        <Scan Work="50">
          <Applicable><OSVersion Compare=">=">10.0</OSVersion></Applicable>
          <Activate><Custom ProcName="DismComponentCleanup"/></Activate>
        </Scan>
      </ScanCollection>
    </Item>
    <Item Name="#Windows事件" Level="3">
      <Group>#系统相关</Group>
      <Scan Work="2">
        <Applicable><ImageFlags>1</ImageFlags></Applicable>
        <Activate>
          <General RootPath="%SystemRoot%" Flags="File">
            <Query>*.evtx</Query>
            <Excluded>keep.evtx</Excluded>
          </General>
        </Activate>
      </Scan>
    </Item>
  </CleanCollection4>
  <DefaultFilterList>
    <Item>pagefile.sys</Item>
    <Item>$Recycle.Bin</Item>
  </DefaultFilterList>
  <WSUS>
    <Warning ID="KB2952664" Type="Hide"/>
    <Warning ID="KB3000483|KB3000850"><ru>Игры не работают</ru><en>Games fail</en></Warning>
  </WSUS>
</Data>"##;

    #[test]
    fn parses_items_groups_and_levels() {
        let set = parse_ruleset(SAMPLE, &Lang::empty()).unwrap();
        assert_eq!(set.cleanup.len(), 2);
        assert_eq!(set.cleanup[0].level, 2);
        assert_eq!(set.cleanup[1].level, 3);
        assert_eq!(set.cleanup[0].group, "Устаревшие файлы");
        assert_eq!(set.cleanup[1].group, "Системное");
        assert_eq!(set.protect, vec!["pagefile.sys", "$Recycle.Bin"]);
    }

    #[test]
    fn parses_both_rule_formats() {
        let set = parse_ruleset(SAMPLE, &Lang::empty()).unwrap();
        // V2: ScanCollection with two variants
        assert_eq!(set.cleanup[0].scans.len(), 2);
        assert_eq!(set.cleanup[0].scans[0].work, 15);
        assert_eq!(set.cleanup[0].scans[1].work, 50);
        // V1: single Scan
        assert_eq!(set.cleanup[1].scans.len(), 1);
    }

    #[test]
    fn parses_general_and_conditions() {
        let set = parse_ruleset(SAMPLE, &Lang::empty()).unwrap();
        let scan = &set.cleanup[1].scans[0];
        match scan.applicable.as_ref().unwrap() {
            Cond::ImageFlags(v) => assert_eq!(*v, 1),
            other => panic!("unexpected condition: {other:?}"),
        }
        match &scan.actions[0] {
            Action::General {
                root,
                flags,
                queries,
                excluded,
            } => {
                assert_eq!(root, "%SystemRoot%");
                assert_eq!(*flags, GeneralFlags::File);
                assert_eq!(queries, &vec!["*.evtx".to_string()]);
                assert_eq!(excluded, &vec!["keep.evtx".to_string()]);
            }
            other => panic!("unexpected action: {other:?}"),
        }
    }

    #[test]
    fn detects_native_engines() {
        let set = parse_ruleset(SAMPLE, &Lang::empty()).unwrap();
        assert_eq!(
            set.cleanup[0].custom_engines(),
            vec!["DismComponentCleanup".to_string()]
        );
        // `DismComponentCleanup` is implemented (shells out to DISM).
        assert!(set.cleanup[0].is_supported());
        assert!(set.cleanup[1].is_supported());
    }

    #[test]
    fn parses_wsus_entries() {
        let set = parse_ruleset(SAMPLE, &Lang::empty()).unwrap();
        assert_eq!(set.wsus.len(), 2);
        assert_eq!(set.wsus[0].kind.as_deref(), Some("Hide"));
        assert_eq!(set.wsus[1].text.as_deref(), Some("Игры не работают"));
    }
}
