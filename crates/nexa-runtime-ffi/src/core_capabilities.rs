//! Built-in synchronous core capability runtime for Nexa OTA programs.
//!
//! Provides deterministic, dependency-free implementations for `Crypto`, `Json`,
//! `Storage`, `Path`, `File.exists`, `Bytes`, `Clipboard`, `Number`, `Locale`,
//! `Network.isOnline`, `NetworkResponse`, UI/environment queries, and event/animation
//! bridge notifications.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};

use nexa_program::{TypeDescriptor, TypeKind};
use nexa_vm::Value;

#[derive(Clone, Debug)]
pub(crate) struct HostEnvMetrics {
    pub screen_width: f64,
    pub screen_height: f64,
    pub is_dark_mode: bool,
    pub can_go_back: bool,
    pub inset_top: f64,
    pub inset_bottom: f64,
    pub inset_leading: f64,
    pub inset_trailing: f64,
}

impl Default for HostEnvMetrics {
    fn default() -> Self {
        Self {
            screen_width: 393.0,
            screen_height: 852.0,
            is_dark_mode: false,
            can_go_back: false,
            inset_top: 59.0,
            inset_bottom: 34.0,
            inset_leading: 0.0,
            inset_trailing: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CoreHostState {
    pub storage: BTreeMap<String, String>,
    pub clipboard: Option<String>,
    pub language_override: Option<String>,
    pub sandbox_root: PathBuf,
    pub env: HostEnvMetrics,
}

impl Default for CoreHostState {
    fn default() -> Self {
        Self {
            storage: BTreeMap::new(),
            clipboard: None,
            language_override: None,
            sandbox_root: std::env::temp_dir().join("nexa-portable-sandbox"),
            env: HostEnvMetrics::default(),
        }
    }
}

pub(crate) fn is_auto_granted_core_capability(name: &str) -> bool {
    (name.starts_with("nexa.core.") && name != "nexa.core.time.sleep")
        || name.starts_with("component-ref.nexa-fast-list-ref.")
}

pub(crate) fn invoke_extended_core(
    stable_id: &str,
    arguments: &[Value],
    types: &[TypeDescriptor],
    core: &mut CoreHostState,
    nav_events: &mut VecDeque<Vec<u8>>,
    make_nav_frame: fn(&str, Option<&Value>) -> Result<Vec<u8>, String>,
) -> Result<Option<Value>, String> {
    let enqueue_ui = |id: &str, payload: Option<Value>, q: &mut VecDeque<Vec<u8>>| -> Result<(), String> {
        let frame = make_nav_frame(id, payload.as_ref())?;
        q.push_back(frame);
        Ok(())
    };

    match stable_id {
        // ---- Crypto ----
        "nexa.core.crypto.sha1" => {
            let text = str_arg(arguments, 0)?;
            Ok(Some(Value::String(hex_lower(&sha1_digest(text.as_bytes())))))
        }
        "nexa.core.crypto.sha256" => {
            let text = str_arg(arguments, 0)?;
            Ok(Some(Value::String(hex_lower(&sha256_digest(text.as_bytes())))))
        }
        "nexa.core.crypto.sha512" => {
            let text = str_arg(arguments, 0)?;
            Ok(Some(Value::String(hex_lower(&sha512_digest(text.as_bytes())))))
        }
        "nexa.core.crypto.hmac-sha256" => {
            let key = str_arg(arguments, 0)?;
            let msg = str_arg(arguments, 1)?;
            Ok(Some(Value::String(hex_lower(&hmac_sha256(
                key.as_bytes(),
                msg.as_bytes(),
            )))))
        }
        "nexa.core.crypto.random-bytes" => {
            let count = i32_arg(arguments, 0)?.max(0) as usize;
            let bytes = random_bytes(count.min(4096))?;
            Ok(Some(Value::String(hex_lower(&bytes))))
        }

        // ---- Json ----
        "nexa.core.json.stringify" => {
            let value = arguments
                .first()
                .ok_or_else(|| "Json.stringify missing value".to_owned())?;
            let type_id = match arguments.get(1) {
                Some(Value::I64(id)) => *id as u32,
                Some(Value::I32(id)) => *id as u32,
                _ => 0,
            };
            let encoded = json_stringify_value(value, type_id, types)?;
            Ok(Some(Value::String(encoded)))
        }
        "nexa.core.json.parse" => {
            let raw = str_arg(arguments, 0)?;
            let value_type_id = match arguments.get(1) {
                Some(Value::I64(id)) => *id as u32,
                _ => return Err("Json.parse missing value type ID".to_owned()),
            };
            let result_type_id = match arguments.get(2) {
                Some(Value::I64(id)) => *id as u32,
                _ => return Err("Json.parse missing result type ID".to_owned()),
            };
            let err_type_id = match arguments.get(3) {
                Some(Value::I64(id)) => *id as u32,
                _ => 0,
            };
            let parsed = json_parse_result(&raw, value_type_id, result_type_id, err_type_id, types)?;
            Ok(Some(parsed))
        }

        // ---- Path & File (sync checks) ----
        "nexa.core.path.documents" => {
            let p = core.sandbox_root.join("documents");
            let _ = std::fs::create_dir_all(&p);
            Ok(Some(Value::String(p.to_string_lossy().into_owned())))
        }
        "nexa.core.path.caches" => {
            let p = core.sandbox_root.join("caches");
            let _ = std::fs::create_dir_all(&p);
            Ok(Some(Value::String(p.to_string_lossy().into_owned())))
        }
        "nexa.core.path.temporary" => {
            let p = core.sandbox_root.join("tmp");
            let _ = std::fs::create_dir_all(&p);
            Ok(Some(Value::String(p.to_string_lossy().into_owned())))
        }
        "nexa.core.path.app-support" => {
            let p = core.sandbox_root.join("support");
            let _ = std::fs::create_dir_all(&p);
            Ok(Some(Value::String(p.to_string_lossy().into_owned())))
        }
        "nexa.core.path.join" => {
            let base = str_arg(arguments, 0)?;
            let component = str_arg(arguments, 1)?;
            let joined = Path::new(&base).join(component.trim_start_matches('/'));
            Ok(Some(Value::String(joined.to_string_lossy().into_owned())))
        }
        "nexa.core.file.exists" => {
            let path = str_arg(arguments, 0)?;
            Ok(Some(Value::Bool(Path::new(&path).exists())))
        }

        // ---- Storage ----
        "nexa.core.storage.get-string" => {
            let key = str_arg(arguments, 0)?;
            Ok(Some(Value::Optional(
                core.storage
                    .get(&format!("s:{key}"))
                    .cloned()
                    .map(|s| Box::new(Value::String(s))),
            )))
        }
        "nexa.core.storage.set-string" => {
            let key = str_arg(arguments, 0)?;
            let val = str_arg(arguments, 1)?;
            core.storage.insert(format!("s:{key}"), val);
            enqueue_ui(stable_id, Some(Value::String(format!("s:{key}"))), nav_events)?;
            Ok(None)
        }
        "nexa.core.storage.get-bool" => {
            let key = str_arg(arguments, 0)?;
            let v = core
                .storage
                .get(&format!("b:{key}"))
                .and_then(|s| s.parse::<bool>().ok())
                .map(|b| Box::new(Value::Bool(b)));
            Ok(Some(Value::Optional(v)))
        }
        "nexa.core.storage.set-bool" => {
            let key = str_arg(arguments, 0)?;
            let val = bool_arg(arguments, 1)?;
            core.storage.insert(format!("b:{key}"), val.to_string());
            enqueue_ui(stable_id, Some(Value::String(format!("b:{key}:{val}"))), nav_events)?;
            Ok(None)
        }
        "nexa.core.storage.get-int64" => {
            let key = str_arg(arguments, 0)?;
            let v = core
                .storage
                .get(&format!("i:{key}"))
                .and_then(|s| s.parse::<i64>().ok())
                .map(|i| Box::new(Value::I64(i)));
            Ok(Some(Value::Optional(v)))
        }
        "nexa.core.storage.set-int64" => {
            let key = str_arg(arguments, 0)?;
            let val = i64_arg(arguments, 1)?;
            core.storage.insert(format!("i:{key}"), val.to_string());
            enqueue_ui(stable_id, Some(Value::String(format!("i:{key}:{val}"))), nav_events)?;
            Ok(None)
        }
        "nexa.core.storage.get-float64" => {
            let key = str_arg(arguments, 0)?;
            let v = core
                .storage
                .get(&format!("f:{key}"))
                .and_then(|s| s.parse::<f64>().ok())
                .map(|f| Box::new(Value::F64(f)));
            Ok(Some(Value::Optional(v)))
        }
        "nexa.core.storage.set-float64" => {
            let key = str_arg(arguments, 0)?;
            let val = f64_arg(arguments, 1)?;
            core.storage.insert(format!("f:{key}"), val.to_string());
            enqueue_ui(stable_id, Some(Value::String(format!("f:{key}:{val}"))), nav_events)?;
            Ok(None)
        }
        "nexa.core.storage.get" => {
            let key = str_arg(arguments, 0)?;
            let type_id = match arguments.get(1) {
                Some(Value::I64(id)) => *id as u32,
                _ => return Err("Storage.get missing type ID".to_owned()),
            };
            let decoded = match core.storage.get(&format!("j:{key}")) {
                Some(raw) => match json_decode_typed(raw, type_id, types) {
                    Ok(val) => Some(Box::new(val)),
                    Err(_) => None,
                },
                None => None,
            };
            Ok(Some(Value::Optional(decoded)))
        }
        "nexa.core.storage.set" => {
            let key = str_arg(arguments, 0)?;
            let val = arguments
                .get(1)
                .ok_or_else(|| "Storage.set missing value".to_owned())?;
            let type_id = match arguments.get(2) {
                Some(Value::I64(id)) => *id as u32,
                _ => 0,
            };
            let json = json_stringify_value(val, type_id, types)?;
            core.storage.insert(format!("j:{key}"), json.clone());
            enqueue_ui(stable_id, Some(Value::String(format!("{key}\n{json}"))), nav_events)?;
            Ok(None)
        }
        "nexa.core.storage.delete" => {
            let key = str_arg(arguments, 0)?;
            for prefix in ["s:", "b:", "i:", "f:", "j:"] {
                core.storage.remove(&format!("{prefix}{key}"));
            }
            enqueue_ui(stable_id, Some(Value::String(key)), nav_events)?;
            Ok(None)
        }
        "nexa.core.storage.clear" => {
            core.storage.clear();
            enqueue_ui(stable_id, None, nav_events)?;
            Ok(None)
        }

        // ---- Clipboard ----
        "nexa.core.clipboard.set-text" => {
            let text = str_arg(arguments, 0)?;
            core.clipboard = Some(text.clone());
            enqueue_ui(stable_id, Some(Value::String(text)), nav_events)?;
            Ok(None)
        }
        "nexa.core.clipboard.get-text" => Ok(Some(Value::Optional(
            core.clipboard.clone().map(|s| Box::new(Value::String(s))),
        ))),
        "nexa.core.clipboard.has-text" => Ok(Some(Value::Bool(
            core.clipboard.as_ref().is_some_and(|s| !s.is_empty()),
        ))),

        // ---- Haptics / Keyboard / Screen / Animation / Events ----
        "nexa.core.haptics.impact"
        | "nexa.core.haptics.notification"
        | "nexa.core.screen.lock-orientation"
        | "nexa.core.ui.animation-begin" => {
            let arg = arguments.first().and_then(|v| match v {
                Value::String(s) => Some(Value::String(s.clone())),
                _ => None,
            });
            enqueue_ui(stable_id, arg, nav_events)?;
            Ok(None)
        }
        "nexa.core.haptics.selection"
        | "nexa.core.keyboard.dismiss"
        | "nexa.core.ui.animation-end" => {
            enqueue_ui(stable_id, None, nav_events)?;
            Ok(None)
        }
        "nexa.core.event.subscribe" => {
            let token = match arguments.first() {
                Some(Value::I64(t)) => *t,
                _ => 0,
            };
            let event = str_arg(arguments, 1)?;
            let fn_id = match arguments.get(2) {
                Some(Value::I64(id)) => *id,
                Some(Value::I32(id)) => i64::from(*id),
                _ => 0,
            };
            enqueue_ui(
                stable_id,
                Some(Value::String(format!("{token}:{event}:{fn_id}"))),
                nav_events,
            )?;
            Ok(None)
        }

        // ---- Number & Locale ----
        "nexa.core.number.format-currency" => {
            let amount = f64_arg(arguments, 0)?;
            let code = str_arg(arguments, 1)?;
            Ok(Some(Value::String(format_currency_basic(amount, &code))))
        }
        "nexa.core.locale.current-language-code" => Ok(Some(Value::String(
            core.language_override
                .clone()
                .unwrap_or_else(|| "en".to_owned()),
        ))),
        "nexa.core.locale.set-language-override" => {
            let code = match arguments.first() {
                Some(Value::Optional(inner)) => inner.as_deref().and_then(|v| match v {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                }),
                Some(Value::String(s)) => Some(s.clone()),
                _ => None,
            };
            core.language_override = code.clone();
            enqueue_ui(
                stable_id,
                code.map(Value::String),
                nav_events,
            )?;
            Ok(None)
        }
        "nexa.core.locale.preferred-language-codes" => {
            let primary = core
                .language_override
                .clone()
                .unwrap_or_else(|| "en".to_owned());
            let mut list = vec![Value::String(primary.clone())];
            if primary != "en" {
                list.push(Value::String("en".to_owned()));
            }
            Ok(Some(Value::List(list)))
        }
        "nexa.core.locale.display-name" | "nexa.core.locale.localized" => {
            let code = str_arg(arguments, 0)?;
            Ok(Some(Value::Optional(Some(Box::new(Value::String(
                language_display_name(&code),
            ))))))
        }

        // ---- Network sync status & NetworkResponse methods ----
        "nexa.core.network.is-online" => Ok(Some(Value::Bool(true))),
        "nexa.core.network-response.get-header" => {
            let headers = network_response_headers(arguments.first())?;
            let target = str_arg(arguments, 1)?.to_ascii_lowercase();
            let found = headers
                .into_iter()
                .find(|(k, _)| k.to_ascii_lowercase() == target)
                .map(|(_, v)| Box::new(Value::String(v)));
            Ok(Some(Value::Optional(found)))
        }
        "nexa.core.network-response.get-headers" => {
            let headers = network_response_headers(arguments.first())?;
            let target = str_arg(arguments, 1)?.to_ascii_lowercase();
            let list = headers
                .into_iter()
                .filter(|(k, _)| k.to_ascii_lowercase() == target)
                .map(|(_, v)| Value::String(v))
                .collect();
            Ok(Some(Value::List(list)))
        }
        "nexa.core.network-response.get-cookie" => {
            let headers = network_response_headers(arguments.first())?;
            let found = headers
                .into_iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
                .map(|(_, v)| v)
                .unwrap_or_default();
            Ok(Some(Value::String(found)))
        }

        // ---- Environment & Adaptive UI ----
        "nexa.core.env.is-regular-width" => Ok(Some(Value::Bool(core.env.screen_width >= 600.0))),
        "nexa.core.env.is-compact-width" => Ok(Some(Value::Bool(core.env.screen_width < 600.0))),
        "nexa.core.env.is-regular-height" => Ok(Some(Value::Bool(core.env.screen_height >= 500.0))),
        "nexa.core.env.is-compact-height" => Ok(Some(Value::Bool(core.env.screen_height < 500.0))),
        "nexa.core.env.screen-width" => Ok(Some(Value::F64(core.env.screen_width))),
        "nexa.core.env.screen-height" => Ok(Some(Value::F64(core.env.screen_height))),
        "nexa.core.env.system-inset" => {
            let edge = i32_arg(arguments, 0)?;
            let val = match edge {
                0 => core.env.inset_top,
                1 => core.env.inset_bottom,
                2 => core.env.inset_leading,
                3 => core.env.inset_trailing,
                _ => 0.0,
            };
            Ok(Some(Value::F64(val)))
        }
        "nexa.core.env.navigation-can-go-back" => Ok(Some(Value::Bool(core.env.can_go_back))),
        "nexa.core.ui.adaptive-color" => {
            let light = str_arg(arguments, 0)?;
            let dark = str_arg(arguments, 1)?;
            Ok(Some(Value::String(if core.env.is_dark_mode { dark } else { light })))
        }

        _ => Err(format!("unsupported core capability {stable_id}")),
    }
}

fn str_arg(arguments: &[Value], index: usize) -> Result<String, String> {
    match arguments.get(index) {
        Some(Value::String(s)) => Ok(s.clone()),
        _ => Err("core capability expected String argument".to_owned()),
    }
}

fn bool_arg(arguments: &[Value], index: usize) -> Result<bool, String> {
    match arguments.get(index) {
        Some(Value::Bool(v)) => Ok(*v),
        _ => Err("core capability expected Bool argument".to_owned()),
    }
}

fn i32_arg(arguments: &[Value], index: usize) -> Result<i32, String> {
    match arguments.get(index) {
        Some(Value::I32(v)) => Ok(*v),
        Some(Value::I64(v)) => i32::try_from(*v).map_err(|_| "I32 overflow".to_owned()),
        _ => Err("core capability expected Int32 argument".to_owned()),
    }
}

fn i64_arg(arguments: &[Value], index: usize) -> Result<i64, String> {
    match arguments.get(index) {
        Some(Value::I64(v)) => Ok(*v),
        Some(Value::I32(v)) => Ok(i64::from(*v)),
        _ => Err("core capability expected Int64 argument".to_owned()),
    }
}

fn f64_arg(arguments: &[Value], index: usize) -> Result<f64, String> {
    match arguments.get(index) {
        Some(Value::F64(v)) => Ok(*v),
        _ => Err("core capability expected Float64 argument".to_owned()),
    }
}

fn network_response_headers(arg: Option<&Value>) -> Result<Vec<(String, String)>, String> {
    let Some(Value::Record { fields, .. }) = arg else {
        return Err("expected NetworkResponse record".to_owned());
    };
    let Some(Value::List(entries)) = fields.get(2) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        if let Value::Record { fields: kv, .. } = entry
            && let (Some(Value::String(k)), Some(Value::String(v))) = (kv.first(), kv.get(1))
        {
            out.push((k.clone(), v.clone()));
        }
    }
    Ok(out)
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn format_currency_basic(amount: f64, code: &str) -> String {
    let symbol = match code.to_ascii_uppercase().as_str() {
        "USD" => "$",
        "EUR" => "€",
        "GBP" => "£",
        "JPY" => "¥",
        other => return format!("{other} {amount:.2}"),
    };
    if code.eq_ignore_ascii_case("JPY") {
        format!("{symbol}{:.0}", amount)
    } else {
        format!("{symbol}{amount:.2}")
    }
}

fn language_display_name(code: &str) -> String {
    match code.to_ascii_lowercase().as_str() {
        "en" => "English".to_owned(),
        "fr" => "Français".to_owned(),
        "es" => "Español".to_owned(),
        "de" => "Deutsch".to_owned(),
        "ja" => "日本語".to_owned(),
        other => other.to_owned(),
    }
}

fn random_bytes(count: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut buf = vec![0u8; count];
    if count == 0 {
        return Ok(buf);
    }
    if let Ok(mut f) = std::fs::File::open("/dev/urandom")
        && f.read_exact(&mut buf).is_ok()
    {
        return Ok(buf);
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1);
    let mut state = nanos as u64 ^ 0x9E37_79B9_7F4A_7C15;
    for b in &mut buf {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *b = (state >> 24) as u8;
    }
    Ok(buf)
}

// ---- Pure Rust SHA-1 / SHA-256 / SHA-512 / HMAC-SHA256 ----

fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn sha256_digest(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn sha512_digest(data: &[u8]) -> [u8; 64] {
    const K: [u64; 80] = [
        0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
        0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
        0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
        0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
        0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
        0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
        0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
        0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
        0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
        0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
        0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
        0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
        0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
        0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
        0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
        0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
        0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
        0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
        0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
        0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
    ];
    let mut h: [u64; 8] = [
        0x6a09e667f3bcc908, 0xbb67ae8584caa73b, 0x3c6ef372fe94f82b, 0xa54ff53a5f1d36f1,
        0x510e527fade682d1, 0x9b05688c2b3e6c1f, 0x1f83d9abfb41bd6b, 0x5be0cd19137e2179,
    ];
    let bit_len = (data.len() as u128).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 128) != 112 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(128) {
        let mut w = [0u64; 80];
        for i in 0..16 {
            w[i] = u64::from_be_bytes([
                chunk[i * 8], chunk[i * 8 + 1], chunk[i * 8 + 2], chunk[i * 8 + 3],
                chunk[i * 8 + 4], chunk[i * 8 + 5], chunk[i * 8 + 6], chunk[i * 8 + 7],
            ]);
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 64];
    for (i, word) in h.iter().enumerate() {
        out[i * 8..(i + 1) * 8].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k_block = [0u8; 64];
    if key.len() > 64 {
        let digest = sha256_digest(key);
        k_block[..32].copy_from_slice(&digest);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k_block[i];
        opad[i] ^= k_block[i];
    }
    let mut inner = Vec::with_capacity(64 + msg.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(msg);
    let inner_hash = sha256_digest(&inner);
    let mut outer = Vec::with_capacity(96);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    sha256_digest(&outer)
}

// ---- Pure Rust Typed JSON Encoder / Decoder ----

fn find_desc(type_id: u32, types: &[TypeDescriptor]) -> Option<&TypeDescriptor> {
    types.iter().find(|d| d.id == type_id)
}

fn json_escape(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn json_stringify_value(
    value: &Value,
    type_id: u32,
    types: &[TypeDescriptor],
) -> Result<String, String> {
    let mut out = String::new();
    write_json_value(value, type_id, types, &mut out)?;
    Ok(out)
}

fn write_json_value(
    value: &Value,
    type_id: u32,
    types: &[TypeDescriptor],
    out: &mut String,
) -> Result<(), String> {
    match value {
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::I32(i) => out.push_str(&i.to_string()),
        Value::I64(i) => out.push_str(&i.to_string()),
        Value::F64(f) => {
            if f.is_finite() {
                out.push_str(&f.to_string());
            } else {
                out.push_str("null");
            }
        }
        Value::String(s) => json_escape(s, out),
        Value::Optional(None) => out.push_str("null"),
        Value::Optional(Some(inner)) => {
            let inner_tid = match find_desc(type_id, types).map(|d| &d.kind) {
                Some(TypeKind::Optional(t)) => *t,
                _ => 0,
            };
            write_json_value(inner, inner_tid, types, out)?;
        }
        Value::List(items) => {
            let desc_kind = find_desc(type_id, types).map(|d| &d.kind);
            if let Some(TypeKind::Map { value: val_tid, .. }) = desc_kind {
                out.push('{');
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    if let Value::Record { fields, .. } = item
                        && fields.len() >= 2
                    {
                        match &fields[0] {
                            Value::String(k) => json_escape(k, out),
                            other => json_escape(&format!("{other:?}"), out),
                        }
                        out.push(':');
                        write_json_value(&fields[1], *val_tid, types, out)?;
                    }
                }
                out.push('}');
            } else {
                let elem_tid = match desc_kind {
                    Some(TypeKind::List(t)) | Some(TypeKind::Set(t)) => *t,
                    _ => 0,
                };
                out.push('[');
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    write_json_value(item, elem_tid, types, out)?;
                }
                out.push(']');
            }
        }
        Value::Record {
            type_id: rec_id,
            fields,
        } => {
            let tid = if *rec_id != 0 { *rec_id } else { type_id };
            let names = match find_desc(tid, types).map(|d| &d.kind) {
                Some(TypeKind::Record(fs)) => Some(fs),
                _ => None,
            };
            out.push('{');
            for (idx, field) in fields.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                let (fname, ftid) = names
                    .and_then(|fs| fs.get(idx))
                    .map(|f| (f.name.as_str(), f.type_id))
                    .unwrap_or(("field", 0));
                json_escape(fname, out);
                out.push(':');
                write_json_value(field, ftid, types, out)?;
            }
            out.push('}');
        }
        Value::Enum {
            type_id: enum_id,
            variant,
            payload,
        } => {
            let tid = if *enum_id != 0 { *enum_id } else { type_id };
            let vinfo = match find_desc(tid, types).map(|d| &d.kind) {
                Some(TypeKind::Enum(vs)) => vs.get(*variant as usize),
                _ => None,
            };
            let vname = vinfo.map(|v| v.name.as_str()).unwrap_or("unknown");
            match payload {
                None => json_escape(vname, out),
                Some(inner) => {
                    let ptid = vinfo.and_then(|v| v.payload_type).unwrap_or(0);
                    out.push('{');
                    json_escape(vname, out);
                    out.push(':');
                    write_json_value(inner, ptid, types, out)?;
                    out.push('}');
                }
            }
        }
        Value::Bytes(bytes) => {
            out.push('[');
            for (idx, b) in bytes.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&b.to_string());
            }
            out.push(']');
        }
        _ => out.push_str("null"),
    }
    Ok(())
}

#[derive(Clone, Debug)]
enum JsonVal {
    Null,
    Bool(bool),
    Num(f64, bool, String),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }
    fn parse_value(&mut self, depth: usize) -> Result<JsonVal, u32> {
        if depth > 64 {
            return Err(0);
        }
        let Some(b) = self.peek() else { return Err(0); };
        match b {
            b'n' => {
                if self.bytes[self.pos..].starts_with(b"null") {
                    self.pos += 4;
                    Ok(JsonVal::Null)
                } else {
                    Err(0)
                }
            }
            b't' => {
                if self.bytes[self.pos..].starts_with(b"true") {
                    self.pos += 4;
                    Ok(JsonVal::Bool(true))
                } else {
                    Err(0)
                }
            }
            b'f' => {
                if self.bytes[self.pos..].starts_with(b"false") {
                    self.pos += 5;
                    Ok(JsonVal::Bool(false))
                } else {
                    Err(0)
                }
            }
            b'"' => self.parse_string().map(JsonVal::Str),
            b'[' => {
                self.pos += 1;
                let mut items = Vec::new();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(JsonVal::Arr(items));
                }
                loop {
                    items.push(self.parse_value(depth + 1)?);
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            return Ok(JsonVal::Arr(items));
                        }
                        _ => return Err(0),
                    }
                }
            }
            b'{' => {
                self.pos += 1;
                let mut entries = Vec::new();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(JsonVal::Obj(entries));
                }
                loop {
                    if self.peek() != Some(b'"') {
                        return Err(0);
                    }
                    let key = self.parse_string()?;
                    if self.peek() != Some(b':') {
                        return Err(0);
                    }
                    self.pos += 1;
                    let val = self.parse_value(depth + 1)?;
                    entries.push((key, val));
                    match self.peek() {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            return Ok(JsonVal::Obj(entries));
                        }
                        _ => return Err(0),
                    }
                }
            }
            b'-' | b'0'..=b'9' => {
                let start = self.pos;
                if self.bytes[self.pos] == b'-' {
                    self.pos += 1;
                }
                let mut is_float = false;
                while self.pos < self.bytes.len() {
                    match self.bytes[self.pos] {
                        b'0'..=b'9' => self.pos += 1,
                        b'.' | b'e' | b'E' | b'+' | b'-' if self.pos > start => {
                            is_float = true;
                            self.pos += 1;
                        }
                        _ => break,
                    }
                }
                let raw = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| 0u32)?;
                let f = raw.parse::<f64>().map_err(|_| 0u32)?;
                Ok(JsonVal::Num(f, is_float, raw.to_owned()))
            }
            _ => Err(0),
        }
    }
    fn parse_string(&mut self) -> Result<String, u32> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(0);
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let esc = *self.bytes.get(self.pos).ok_or(0u32)?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'b' => out.push('\x08'),
                        b'f' => out.push('\x0c'),
                        b'u' => {
                            let hex = self.bytes.get(self.pos..self.pos + 4).ok_or(0u32)?;
                            self.pos += 4;
                            let code = u32::from_str_radix(
                                std::str::from_utf8(hex).map_err(|_| 0u32)?,
                                16,
                            )
                            .map_err(|_| 0u32)?;
                            out.push(char::from_u32(code).ok_or(0u32)?);
                        }
                        _ => return Err(0),
                    }
                }
                _ => {
                    let rest = std::str::from_utf8(&self.bytes[self.pos - 1..]).map_err(|_| 0u32)?;
                    let ch = rest.chars().next().ok_or(0u32)?;
                    self.pos += ch.len_utf8() - 1;
                    out.push(ch);
                }
            }
        }
        Err(0)
    }
}

fn json_decode_typed(raw: &str, type_id: u32, types: &[TypeDescriptor]) -> Result<Value, u32> {
    let mut parser = JsonParser {
        bytes: raw.as_bytes(),
        pos: 0,
    };
    let parsed = parser.parse_value(0)?;
    if parser.peek().is_some() {
        return Err(0);
    }
    convert_json_val(&parsed, type_id, types)
}

fn json_parse_result(
    raw: &str,
    value_type_id: u32,
    result_type_id: u32,
    err_type_id: u32,
    types: &[TypeDescriptor],
) -> Result<Value, String> {
    match json_decode_typed(raw, value_type_id, types) {
        Ok(val) => Ok(Value::Enum {
            type_id: result_type_id,
            variant: 0,
            payload: Some(Box::new(val)),
        }),
        Err(err_variant) => Ok(Value::Enum {
            type_id: result_type_id,
            variant: 1,
            payload: Some(Box::new(Value::Enum {
                type_id: err_type_id,
                variant: err_variant,
                payload: None,
            })),
        }),
    }
}

fn convert_json_val(j: &JsonVal, type_id: u32, types: &[TypeDescriptor]) -> Result<Value, u32> {
    match type_id {
        1 => match j {
            JsonVal::Str(s) => Ok(Value::String(s.clone())),
            _ => Err(1),
        },
        2 => match j {
            JsonVal::Bool(b) => Ok(Value::Bool(*b)),
            _ => Err(1),
        },
        3 => match j {
            JsonVal::Num(_, false, raw) => raw.parse::<i32>().map(Value::I32).map_err(|_| 3),
            JsonVal::Num(f, true, _) if f.fract() == 0.0 => Ok(Value::I32(*f as i32)),
            _ => Err(1),
        },
        4 => match j {
            JsonVal::Num(_, false, raw) => raw.parse::<i64>().map(Value::I64).map_err(|_| 3),
            JsonVal::Num(f, true, _) if f.fract() == 0.0 => Ok(Value::I64(*f as i64)),
            _ => Err(1),
        },
        5 => match j {
            JsonVal::Num(f, _, _) => Ok(Value::F64(*f)),
            _ => Err(1),
        },
        _ => {
            let desc = find_desc(type_id, types).ok_or(1u32)?;
            match &desc.kind {
                TypeKind::Bool => convert_json_val(j, 2, types),
                TypeKind::I32 => convert_json_val(j, 3, types),
                TypeKind::I64 | TypeKind::TaskHandle => convert_json_val(j, 4, types),
                TypeKind::F64 => convert_json_val(j, 5, types),
                TypeKind::String => convert_json_val(j, 1, types),
                TypeKind::Optional(inner) => match j {
                    JsonVal::Null => Ok(Value::Optional(None)),
                    other => Ok(Value::Optional(Some(Box::new(convert_json_val(
                        other, *inner, types,
                    )?)))),
                },
                TypeKind::List(elem) | TypeKind::Set(elem) => {
                    let JsonVal::Arr(arr) = j else { return Err(1); };
                    let mut items = Vec::with_capacity(arr.len());
                    for item in arr {
                        items.push(convert_json_val(item, *elem, types)?);
                    }
                    Ok(Value::List(items))
                }
                TypeKind::Map {
                    value: val_tid,
                    pair: pair_tid,
                    ..
                } => {
                    let JsonVal::Obj(entries) = j else { return Err(1); };
                    let mut items = Vec::with_capacity(entries.len());
                    for (k, v) in entries {
                        let decoded_v = convert_json_val(v, *val_tid, types)?;
                        items.push(Value::Record {
                            type_id: *pair_tid,
                            fields: vec![Value::String(k.clone()), decoded_v],
                        });
                    }
                    Ok(Value::List(items))
                }
                TypeKind::Record(fields) => {
                    let JsonVal::Obj(entries) = j else { return Err(1); };
                    let mut out = Vec::with_capacity(fields.len());
                    for f in fields {
                        if let Some((_, val)) = entries.iter().find(|(k, _)| k == &f.name) {
                            out.push(convert_json_val(val, f.type_id, types)?);
                        } else if let Some(d) = find_desc(f.type_id, types)
                            && matches!(d.kind, TypeKind::Optional(_))
                        {
                            out.push(Value::Optional(None));
                        } else {
                            return Err(2);
                        }
                    }
                    Ok(Value::Record {
                        type_id,
                        fields: out,
                    })
                }
                TypeKind::Enum(variants) => match j {
                    JsonVal::Str(name) => {
                        let idx = variants
                            .iter()
                            .position(|v| &v.name == name && v.payload_type.is_none())
                            .ok_or(3u32)?;
                        Ok(Value::Enum {
                            type_id,
                            variant: idx as u32,
                            payload: None,
                        })
                    }
                    JsonVal::Obj(entries) if entries.len() == 1 => {
                        let (name, payload_j) = &entries[0];
                        let idx = variants.iter().position(|v| &v.name == name).ok_or(3u32)?;
                        let payload = match variants[idx].payload_type {
                            None => None,
                            Some(ptid) => Some(Box::new(convert_json_val(payload_j, ptid, types)?)),
                        };
                        Ok(Value::Enum {
                            type_id,
                            variant: idx as u32,
                            payload,
                        })
                    }
                    _ => Err(1),
                },
                TypeKind::Bytes => {
                    let JsonVal::Arr(arr) = j else { return Err(1); };
                    let mut bytes = Vec::with_capacity(arr.len());
                    for item in arr {
                        let JsonVal::Num(f, _, _) = item else { return Err(1); };
                        bytes.push(*f as u8);
                    }
                    Ok(Value::Bytes(bytes))
                }
                TypeKind::Class(_) => Err(1),
            }
        }
    }
}
