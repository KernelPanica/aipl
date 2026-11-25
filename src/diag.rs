/// Машиночитаемая диагностика: код класса ошибки и место.
/// Схема кодов: E01xx лексер, E02xx парсер, E03xx манифесты/загрузка,
/// E04xx типы/вывод, E05xx память, E06xx доступ, E07xx поток управления,
/// E08xx контракты, E09xx IR, E10xx сборка.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diag {
    pub code: &'static str,
    pub location: Option<String>,
    pub message: String,
}

const RULES: &[(&str, &str)] = &[
    ("invalid expression character", "E0101"),
    ("unterminated string literal", "E0102"),
    ("invalid numeric literal", "E0103"),
    ("tab ", "E0104"),
    ("indentation", "E0105"),
    ("trailing tokens", "E0201"),
    ("expected", "E0202"),
    ("duplicate function", "E0203"),
    ("duplicate parameter", "E0204"),
    ("duplicate struct", "E0205"),
    ("duplicate variant", "E0206"),
    ("invalid identifier", "E0207"),
    ("unsupported dependency", "E0301"),
    ("unknown dependency target", "E0302"),
    ("reserved module math", "E0303"),
    ("missing core.aipl", "E0304"),
    ("missing main:", "E0305"),
    ("unknown module", "E0306"),
    ("type mismatch", "E0401"),
    ("cannot infer", "E0402"),
    ("unknown variable", "E0403"),
    ("undeclared variable", "E0404"),
    ("duplicate variable", "E0405"),
    ("unknown field", "E0406"),
    ("unknown type", "E0407"),
    ("requires array indirection", "E0408"),
    ("recursive type", "E0408"),
    ("duplicate type name", "E0409"),
    ("cannot assign to parameter", "E0501"),
    ("cannot mutate parameter", "E0502"),
    ("module access denied", "E0601"),
    ("math access denied", "E0602"),
    ("io only allowed in core", "E0603"),
    ("print only allowed in core", "E0604"),
    ("type access denied", "E0605"),
    ("unknown or unavailable function", "E0606"),
    ("missing return", "E0701"),
    ("unreachable", "E0702"),
    ("outside loop", "E0703"),
    ("non-exhaustive match", "E0704"),
    ("duplicate branch", "E0705"),
    ("_ must be the last branch", "E0706"),
    ("degenerate", "E0707"),
    ("unknown constructor", "E0708"),
    ("unknown contract target", "E0801"),
    ("contract outside proof fragment", "E0802"),
    ("not all contracts are PROVEN", "E0803"),
    ("duplicate contract", "E0804"),
    ("unknown parameter", "E0805"),
    ("native compilation failed", "E1001"),
    ("rustc:", "E1002"),
];

const IR_PREFIX: &str = "ir ";

pub fn code_for(message: &str) -> &'static str {
    let m = message.to_lowercase();
    if m.starts_with(IR_PREFIX) || m.contains(": phi ") || m.contains("dominat") {
        return "E0901";
    }
    for (needle, code) in RULES {
        if m.contains(needle) {
            return code;
        }
    }
    "E0001"
}

fn looks_like_location(head: &str) -> bool {
    if head.contains(' ') {
        return false;
    }
    // путь:строка или func.key
    head.contains(".aipl:")
        || (head.contains('.')
            && head
                .split('.')
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')))
}

pub fn analyze(message: &str) -> Diag {
    let code = code_for(message);
    let mut rest = message;
    let mut location = None;
    let stripped = rest
        .strip_prefix("contract ")
        .or_else(|| rest.strip_prefix("ir "));
    if let Some(r) = stripped {
        if let Some((head, tail)) = r.split_once(": ") {
            if looks_like_location(head) {
                location = Some(head.to_string());
                rest = tail;
            }
        }
    }
    if location.is_none() {
        if let Some((head, tail)) = rest.split_once(": ") {
            if looks_like_location(head) {
                location = Some(head.to_string());
                rest = tail;
            }
        }
    }
    Diag {
        code,
        location,
        message: rest.to_string(),
    }
}

impl Diag {
    pub fn to_json(&self) -> String {
        let location = match &self.location {
            Some(l) => format!("\"{l}\""),
            None => "null".into(),
        };
        format!(
            "{{\"code\": \"{}\", \"location\": {}, \"message\": {:?}}}",
            self.code, location, self.message
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_path_location() {
        let d = analyze("/tmp/x/calc.aipl:2: invalid identifier: value +");
        assert_eq!(d.code, "E0207");
        assert_eq!(d.location.as_deref(), Some("/tmp/x/calc.aipl:2"));
        assert_eq!(d.message, "invalid identifier: value +");
    }

    #[test]
    fn extracts_function_location() {
        let d = analyze("calc.f: cannot infer parameter types");
        assert_eq!(d.code, "E0402");
        assert_eq!(d.location.as_deref(), Some("calc.f"));
    }

    #[test]
    fn no_location_for_plain_message() {
        let d = analyze("type mismatch: int vs string");
        assert_eq!(d.code, "E0401");
        assert_eq!(d.location, None);
    }

    #[test]
    fn json_shape() {
        let d = analyze("type mismatch: int vs string");
        assert_eq!(
            d.to_json(),
            "{\"code\": \"E0401\", \"location\": null, \"message\": \"type mismatch: int vs string\"}"
        );
    }
}
