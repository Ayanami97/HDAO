//! Legacy Xiaomi cloud wire format. RC4-drop1024 is required by this API;
//! it is not used for local credential storage or as a general cipher.
//! Crypto framing adapted from micloud/miutils.py, MIT, (C) 2020 Sammy Svensson.

use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{digest, rand::{SecureRandom, SystemRandom}};
use serde_json::{json, Value};
use std::{collections::HashMap, io::Read, time::{SystemTime, UNIX_EPOCH}};

pub(super) const MAX_BODY: u64 = 8 * 1024 * 1024;

pub(super) fn random_hex(bytes: usize) -> Result<String, String> {
    let mut data = vec![0u8; bytes];
    SystemRandom::new().fill(&mut data).map_err(|_| "无法生成安全随机数")?;
    Ok(data.iter().map(|b| format!("{b:02x}")).collect())
}

pub(super) fn nonce() -> Result<String, String> {
    let mut data = [0u8; 12];
    SystemRandom::new().fill(&mut data[..8]).map_err(|_| "无法生成请求随机数")?;
    let minutes = (SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| "系统时间无效")?.as_secs() / 60) as u32;
    data[8..].copy_from_slice(&minutes.to_be_bytes());
    Ok(STANDARD.encode(data))
}

fn signed_nonce(secret: &str, nonce: &str) -> Result<Vec<u8>, String> {
    let mut data = STANDARD.decode(secret).map_err(|_| "米家登录凭据无效，请重新扫码")?;
    data.extend(STANDARD.decode(nonce).map_err(|_| "请求随机数无效")?);
    Ok(digest::digest(&digest::SHA256, &data).as_ref().to_vec())
}

fn signature(uri: &str, signed: &str, params: &[(&str, String)]) -> String {
    let mut data = format!("POST&{uri}");
    for (key, value) in params { data.push_str(&format!("&{key}={value}")); }
    data.push('&'); data.push_str(signed);
    STANDARD.encode(digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, data.as_bytes()).as_ref())
}

fn rc4(key: &[u8], input: &[u8]) -> Result<Vec<u8>, String> {
    if key.is_empty() { return Err("无效的米家会话密钥".into()); }
    let mut state = [0u8; 256];
    for (i, item) in state.iter_mut().enumerate() { *item = i as u8; }
    let mut j = 0usize;
    for i in 0..256 { j = (j + state[i] as usize + key[i % key.len()] as usize) & 255; state.swap(i,j); }
    let (mut i, mut j) = (0usize,0usize);
    let mut next = || {
        i = (i + 1) & 255; j = (j + state[i] as usize) & 255;
        state.swap(i,j); state[(state[i] as usize + state[j] as usize) & 255]
    };
    for _ in 0..1024 { next(); }
    Ok(input.iter().map(|byte| byte ^ next()).collect())
}

pub(super) fn encode(uri: &str, data: &Value, secret: &str, nonce: &str) -> Result<Vec<(String,String)>,String> {
    let key = signed_nonce(secret, nonce)?;
    let signed = STANDARD.encode(&key);
    let raw = data.to_string();
    let hash = signature(uri, &signed, &[("data", raw.clone())]);
    let encrypted = vec![("data", STANDARD.encode(rc4(&key, raw.as_bytes())?)),
                         ("rc4_hash__", STANDARD.encode(rc4(&key, hash.as_bytes())?))];
    let sig = signature(uri, &signed, &encrypted);
    let mut params: Vec<_> = encrypted.into_iter().map(|(k,v)|(k.to_owned(),v)).collect();
    params.extend([("signature".into(),sig),("ssecurity".into(),secret.into()),("_nonce".into(),nonce.into())]);
    Ok(params)
}

pub(super) fn decode(body: &[u8], secret: &str, nonce: &str) -> Result<Value,String> {
    if let Ok(value) = serde_json::from_slice(body) { return Ok(value); }
    let body = std::str::from_utf8(body).map_err(|_| "米家返回了无法识别的数据")?.trim();
    let encrypted = STANDARD.decode(body).map_err(|_| "米家返回了无法识别的数据")?;
    let clear = rc4(&signed_nonce(secret,nonce)?, &encrypted)?;
    let bytes = if clear.starts_with(&[0x1f,0x8b]) {
        let mut bytes = Vec::new();
        flate2::read::GzDecoder::new(clear.as_slice()).take(MAX_BODY + 1).read_to_end(&mut bytes)
            .map_err(|_| "米家响应解压失败")?;
        if bytes.len() as u64 > MAX_BODY { return Err("米家响应过大".into()); }
        bytes
    } else { clear };
    serde_json::from_slice(&bytes).map_err(|_| "米家返回了无法识别的数据".into())
}

pub(super) fn value_string(value: &Value) -> String {
    match value { Value::String(value) => value.clone(), Value::Number(value) => value.to_string(), _ => String::new() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Property { pub siid: u64, pub piid: u64, pub writable: bool }
impl Property {
    pub fn query(&self, did: &str) -> Value { json!({"did":did,"siid":self.siid,"piid":self.piid}) }
    pub fn matches(&self, value: &Value) -> bool { value["siid"].as_u64()==Some(self.siid) && value["piid"].as_u64()==Some(self.piid) }
}
#[derive(Clone, Debug, Default)]
pub(super) struct Properties { pub battery: Option<Property>, pub power: Option<Property> }

fn urn_name(value: &Value) -> &str { value.as_str().and_then(|s|s.split(':').nth(3)).unwrap_or("") }

/// Only expose a single unambiguous main on/off property. Indicator LEDs,
/// alarms, child locks and multi-channel switches are never guessed as power.
pub(super) fn properties(spec: &Value) -> Properties {
    let mut result = Properties::default();
    let mut main = Vec::new();
    let mut fallback = Vec::new();
    let primary = urn_name(&spec["type"]);
    for service in spec["services"].as_array().into_iter().flatten() {
        let Some(siid) = service["iid"].as_u64() else { continue; };
        let name = urn_name(&service["type"]);
        for prop in service["properties"].as_array().into_iter().flatten() {
            let Some(piid) = prop["iid"].as_u64() else { continue; };
            let access: Vec<_> = prop["access"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            if !access.contains(&"read") { continue; }
            let property = Property { siid, piid, writable:access.contains(&"write") };
            match urn_name(&prop["type"]) {
                "battery-level" if prop["format"] != "bool" && result.battery.is_none() => result.battery = Some(property),
                "on" if prop["format"] == "bool" => {
                    if name==primary && !name.is_empty() { main.push(property); }
                    else if matches!(name,"light"|"outlet"|"switch"|"fan"|"air-conditioner"|"air-purifier"|"air-fresh"|"heater"|"humidifier"|"dehumidifier"|"water-heater"|"vacuum"|"washer"|"curtain") { fallback.push(property); }
                }
                _=>{}
            }
        }
    }
    result.power = if main.len()==1 { main.pop() } else if main.is_empty() && fallback.len()==1 { fallback.pop() } else { None };
    result
}

pub(super) fn percentage(value: &Value) -> Option<u8> {
    let number = value.as_f64().or_else(||value.as_str()?.parse().ok())?;
    (number.is_finite() && (0.0..=100.0).contains(&number)).then(||number.round() as u8)
}

pub(super) fn room_map(homes: &[Value]) -> HashMap<String,(String,String)> {
    let mut map = HashMap::new();
    for home in homes {
        for room in home["roomlist"].as_array().into_iter().flatten() {
            for did in room["dids"].as_array().into_iter().flatten() {
                map.insert(value_string(did),(home["name"].as_str().unwrap_or("未命名家庭").into(),room["name"].as_str().unwrap_or("未分配房间").into()));
            }
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc4_drop_matches_rfc6229_offset_1024() {
        assert_eq!(rc4(&[1,2,3,4,5], &[0;16]).unwrap(), vec![0x30,0xab,0xbc,0xc7,0xc2,0x0b,0x01,0x60,0x9f,0x23,0xee,0x2d,0x5f,0x6b,0xb7,0xdf]);
        assert!(rc4(&[],b"x").is_err());
    }

    #[test]
    fn encrypted_response_and_plain_errors_decode() {
        let secret = STANDARD.encode(b"0123456789abcdef");
        let nonce = STANDARD.encode([7u8;12]);
        let clear = json!({"code":0,"result":{"测试":42}}).to_string();
        let body = STANDARD.encode(rc4(&signed_nonce(&secret,&nonce).unwrap(),clear.as_bytes()).unwrap());
        assert_eq!(decode(body.as_bytes(),&secret,&nonce).unwrap()["result"]["测试"],42);
        assert_eq!(decode(br#"{"code":3}"#,&secret,&nonce).unwrap()["code"],3);
        assert!(decode(b"not base64",&secret,&nonce).is_err());
    }

    #[test]
    fn parameters_preserve_xiaomi_signature_order() {
        let params = encode("/miotspec/prop/get",&json!({"params":[]}),&STANDARD.encode(b"0123456789abcdef"),&STANDARD.encode([7u8;12])).unwrap();
        assert_eq!(params.iter().map(|(k,_)|k.as_str()).collect::<Vec<_>>(),vec!["data","rc4_hash__","signature","ssecurity","_nonce"]);
        let raw = decode(params[0].1.as_bytes(),&params[3].1,&params[4].1).unwrap();
        assert_eq!(raw,json!({"params":[]}));
    }

    fn service(name: &str, siid:u64, writable:bool) -> Value {
        json!({"iid":siid,"type":format!("urn:miot-spec-v2:service:{name}:0001"),"properties":[{"iid":1,"type":"urn:miot-spec-v2:property:on:0002","format":"bool","access":if writable {vec!["read","write"]}else{vec!["read"]}}]})
    }

    #[test]
    fn chooses_main_power_and_never_indicator_or_ambiguous_channel() {
        let spec = json!({"type":"urn:miot-spec-v2:device:fan:001","services":[service("indicator-light",3,true),service("fan",2,true)]});
        assert_eq!(properties(&spec).power.unwrap().siid,2);
        assert!(properties(&json!({"services":[service("indicator-light",3,true)]})).power.is_none());
        assert!(properties(&json!({"type":"urn:miot-spec-v2:device:switch:001","services":[service("switch",2,true),service("switch",3,true)]})).power.is_none());
        assert!(!properties(&json!({"services":[service("outlet",2,false)]})).power.unwrap().writable);
    }

    #[test]
    fn validates_percentages_and_room_ids() {
        assert_eq!(percentage(&json!(0)),Some(0)); assert_eq!(percentage(&json!(100)),Some(100));
        assert_eq!(percentage(&json!("19")),Some(19));
        for bad in [json!(-1),json!(101),json!(true),Value::Null] { assert_eq!(percentage(&bad),None); }
        let map = room_map(&[json!({"name":"家","roomlist":[{"name":"客厅","dids":[12,"13"]}]})]);
        assert_eq!(map.get("12"),Some(&("家".into(),"客厅".into())));
        assert_eq!(map.get("12"),map.get("13"));
    }
}
