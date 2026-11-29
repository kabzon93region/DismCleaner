//! Localization: `#key` strings from `Data.xml` are resolved through
//! `Languages/<lang>.xml` (`<String Target="…" Link="…"/>`).

use std::collections::HashMap;

/// Fallback translations for the six cleanup groups, used when the language
/// file does not contain the key (or no language file was supplied at all).
fn group_fallback() -> Vec<(&'static str, &'static str)> {
    vec![
        ("缓存文件", crate::tr!("Кэш-файлы")),
        ("临时文件", crate::tr!("Временные файлы")),
        ("过期文件", crate::tr!("Устаревшие файлы")),
        ("系统相关", crate::tr!("Системное")),
        ("应用程序", crate::tr!("Приложения")),
        ("备份文件", crate::tr!("Резервные копии")),
        ("其他", crate::tr!("Прочее")),
    ]
}

/// Strings that the shipped `ru.xml` does not cover (verified against the file).
fn extra_fallback() -> Vec<(&'static str, &'static str)> {
    vec![
        ("NuGet包缓存", crate::tr!("Кэш пакетов NuGet")),
        (
            "引用了NuGet包的.NET应用程序在使用Visual Studio生成时产生的缓存（尤其是使用WinUI3构建的应用程序）。",
            crate::tr!(
                "Кэш, который появляется при сборке .NET-приложений с NuGet-пакетами в Visual Studio (особенно приложений на WinUI 3)."
            ),
        ),
        (
            "Windows Defender保护历史记录",
            crate::tr!("История защиты Защитника Windows"),
        ),
        (
            "Windows Defender保护历史记录存放了Windows Defender日志，日志过多会导致打开保护历史记录记录闪退",
            crate::tr!(
                "Журнал Защитника Windows. При большом объёме журнала окно истории защиты может закрываться с ошибкой."
            ),
        ),
    ]
}

#[derive(Debug, Default, Clone)]
pub struct Lang {
    map: HashMap<String, String>,
    pub name: String,
}

impl Lang {
    pub fn empty() -> Lang {
        Lang {
            map: HashMap::new(),
            name: "none".to_string(),
        }
    }

    /// Parse a Dism++ language file. Errors are soft: a broken file yields an
    /// empty map instead of failing the application.
    pub fn parse(xml: &str, name: &str) -> Lang {
        let mut map = HashMap::new();
        if let Ok(doc) = roxmltree::Document::parse(xml) {
            for node in doc.descendants() {
                if !node.is_element() || node.tag_name().name() != "String" {
                    continue;
                }
                let target = node.attribute("Target").unwrap_or("").trim();
                let link = node.attribute("Link").unwrap_or("").trim();
                if !target.is_empty() && !link.is_empty() && target != link {
                    map.insert(target.to_string(), link.to_string());
                }
            }
        }
        Lang {
            map,
            name: name.to_string(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Translate a raw rule string. `#` prefix is stripped by the caller.
    pub fn tr(&self, raw: &str) -> String {
        let key = raw.trim();
        if let Some(v) = self.map.get(key) {
            return v.clone();
        }
        for (k, v) in group_fallback() {
            if k == key {
                return v.to_string();
            }
        }
        for (k, v) in extra_fallback() {
            if k == key {
                return v.to_string();
            }
        }
        if key.is_empty() {
            "—".to_string()
        } else {
            key.to_string()
        }
    }

    /// Translate a group name, preferring the group fallback table.
    pub fn group(&self, raw: &str) -> String {
        let key = raw.trim().trim_start_matches('#');
        for (k, v) in group_fallback() {
            if k == key {
                return v.to_string();
            }
        }
        self.tr(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pairs_and_entities() {
        let xml = r#"<Data><StringMaps>
            <String Target="文件(&amp;F)" Link="&amp;File"/>
            <String Target="过期文件" Link="Устаревшие файлы"/>
        </StringMaps></Data>"#;
        let l = Lang::parse(xml, "en");
        assert_eq!(l.tr("文件(&F)"), "&File");
        assert_eq!(l.tr("过期文件"), "Устаревшие файлы");
    }

    #[test]
    fn group_fallback_wins() {
        let l = Lang::empty();
        assert_eq!(l.group("#缓存文件"), "Кэш-файлы");
        assert_eq!(l.group("其他"), "Прочее");
    }

    #[test]
    fn unknown_key_is_returned_as_is() {
        let l = Lang::empty();
        assert_eq!(l.tr("something"), "something");
    }
}
