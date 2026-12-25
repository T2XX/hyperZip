//! 国密 SM2 (GM/T 0003-2012) 数字签名与验签模块。
//!
//! 结合 SM3 摘要 (`compute_file_hash(path, HashAlgorithm::Sm3, cancel)`) 对任意文件、
//! 归档或校验清单进行 SM2 签名与离线验签，避免大文件一次性读入内存。
//! 签名文件默认为 `<target>.sm2`（JSON 格式，包含 `distid`、公钥 SEC1 十六进制、
//! SM3 摘要与 64 字节裸签名十六进制）。
//!
//! > **互操作说明**：`sign_file_sm2` / `verify_file_sm2` 的实际签名消息是
//! > `sm3_digest.as_bytes()`（即文件 SM3 摘要的小写十六进制 ASCII 字符串），
//! > 而非原始文件字节流。若需与 OpenSSL / GmSSL 直接对原文件验签，请改用
//! > [`sign_file_sm2_der`] / [`verify_file_sm2_der`]（或底层的
//! > [`sm2_sign_bytes`] / [`sm2_verify_bytes`] 自行传入原始消息）。

use crate::error::{HyperError, HyperResult};
use crate::hash::{compute_file_hash, HashAlgorithm};
use crate::types::CancelToken;
use serde::{Deserialize, Serialize};
use sm2::dsa::signature::{Signer, Verifier};
use sm2::dsa::{Signature, SigningKey, VerifyingKey};
use sm2::elliptic_curve::Generate;
use sm2::SecretKey;
use std::path::Path;
use zeroize::Zeroizing;

/// 默认区分标识符（GM/T 0009-2012 推荐默认值为 `1234567812345678`）。
pub const DEFAULT_DIST_ID: &str = "1234567812345678";

/// 生成的 SM2 密钥对（十六进制编码）。
///
/// 私钥字段使用 `Zeroizing<String>` 包装，释放时自动清零内存。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sm2KeyPair {
    /// 区分标识符（distid）。
    pub dist_id: String,
    /// 私钥 32 字节十六进制字符串（内存释放时自动清零）。
    #[serde(with = "zeroizing_string_serde")]
    pub secret_key_hex: Zeroizing<String>,
    /// 公钥未压缩 SEC1 65 字节十六进制字符串。
    pub public_key_hex: String,
}

mod zeroizing_string_serde {
    use serde::{Deserialize, Deserializer, Serializer};
    use zeroize::Zeroizing;

    pub fn serialize<S>(val: &Zeroizing<String>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(val.as_str())
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Zeroizing<String>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        Ok(Zeroizing::new(s))
    }
}

/// 持久化在 `.sm2` 文件中的 SM2 签名信封。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sm2SignatureFile {
    /// 格式版本。
    pub version: u32,
    /// 签名算法标识。
    pub algorithm: String,
    /// 区分标识符（distid）。
    pub dist_id: String,
    /// 原文件名（仅供参考，验签不依赖路径）。
    pub file_name: String,
    /// 文件 SM3 摘要（十六进制）。
    pub sm3_digest: String,
    /// 签名者公钥（SEC1 十六进制）。
    pub public_key_hex: String,
    /// SM2 签名（64 字节 r||s 十六进制）。
    pub signature_hex: String,
}

/// 验签结果报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sm2VerifyReport {
    pub ok: bool,
    pub dist_id: String,
    pub public_key_hex: String,
    pub expected_sm3: String,
    pub actual_sm3: String,
    pub error: Option<String>,
}

/// 生成新的 SM2 密钥对。
pub fn generate_sm2_keypair(dist_id: Option<&str>) -> HyperResult<Sm2KeyPair> {
    let dist_id = dist_id
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_DIST_ID)
        .to_string();
    let sk = SecretKey::generate();
    let signing_key = SigningKey::new(&dist_id, &sk)
        .map_err(|e| HyperError::InvalidArgument(format!("SM2 keygen failed: {e}")))?;
    let sk_bytes = Zeroizing::new(sk.to_bytes());
    let pk_bytes = signing_key.verifying_key().to_sec1_bytes();
    Ok(Sm2KeyPair {
        dist_id,
        secret_key_hex: Zeroizing::new(hex::encode(*sk_bytes)),
        public_key_hex: hex::encode(pk_bytes),
    })
}

/// 使用 SM2 私钥对字节切片签名，返回 64 字节 `r||s` 十六进制签名。
pub fn sm2_sign_bytes(
    data: &[u8],
    secret_key_hex: &str,
    dist_id: Option<&str>,
) -> HyperResult<String> {
    let dist_id = dist_id.filter(|s| !s.is_empty()).unwrap_or(DEFAULT_DIST_ID);
    let sk_bytes =
        Zeroizing::new(hex::decode(secret_key_hex.trim()).map_err(|e| {
            HyperError::InvalidArgument(format!("Invalid SM2 secret key hex: {e}"))
        })?);
    let sk = SecretKey::from_slice(&sk_bytes)
        .map_err(|e| HyperError::InvalidArgument(format!("Invalid SM2 secret key: {e}")))?;
    let signing_key = SigningKey::new(dist_id, &sk)
        .map_err(|e| HyperError::InvalidArgument(format!("SM2 signing key init failed: {e}")))?;
    let sig: Signature = signing_key.sign(data);
    Ok(hex::encode(sig.to_bytes()))
}

/// 使用 SM2 公钥验证字节切片签名。
pub fn sm2_verify_bytes(
    data: &[u8],
    signature_hex: &str,
    public_key_hex: &str,
    dist_id: Option<&str>,
) -> HyperResult<bool> {
    let dist_id = dist_id.filter(|s| !s.is_empty()).unwrap_or(DEFAULT_DIST_ID);
    let pk_bytes = hex::decode(public_key_hex.trim())
        .map_err(|e| HyperError::InvalidArgument(format!("Invalid SM2 public key hex: {e}")))?;
    let sig_bytes = hex::decode(signature_hex.trim())
        .map_err(|e| HyperError::InvalidArgument(format!("Invalid SM2 signature hex: {e}")))?;
    if sig_bytes.len() != Signature::BYTE_SIZE {
        return Err(HyperError::InvalidArgument(format!(
            "Invalid SM2 signature length: expected {}, got {}",
            Signature::BYTE_SIZE,
            sig_bytes.len()
        )));
    }
    let vk = VerifyingKey::from_sec1_bytes(dist_id, &pk_bytes)
        .map_err(|e| HyperError::InvalidArgument(format!("Invalid SM2 public key: {e}")))?;
    let sig = Signature::from_slice(&sig_bytes)
        .map_err(|e| HyperError::InvalidArgument(format!("Invalid SM2 signature: {e}")))?;
    Ok(vk.verify(data, &sig).is_ok())
}

/// 计算文件的 SM3 摘要并使用 SM2 私钥签署，返回签名信封并可选写入 `.sm2` 文件。
pub fn sign_file_sm2(
    target_path: &Path,
    secret_key_hex: &str,
    dist_id: Option<&str>,
    out_sig_path: Option<&Path>,
    cancel: Option<&CancelToken>,
) -> HyperResult<Sm2SignatureFile> {
    let dist_id = dist_id
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_DIST_ID)
        .to_string();
    let sm3_digest = compute_file_hash(target_path, HashAlgorithm::Sm3, cancel)?;

    let sk_bytes =
        Zeroizing::new(hex::decode(secret_key_hex.trim()).map_err(|e| {
            HyperError::InvalidArgument(format!("Invalid SM2 secret key hex: {e}"))
        })?);
    let sk = SecretKey::from_slice(&sk_bytes)
        .map_err(|e| HyperError::InvalidArgument(format!("Invalid SM2 secret key: {e}")))?;
    let signing_key = SigningKey::new(&dist_id, &sk)
        .map_err(|e| HyperError::InvalidArgument(format!("SM2 signing key init failed: {e}")))?;

    let sig: Signature = signing_key.sign(sm3_digest.as_bytes());
    let file_name = target_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    let envelope = Sm2SignatureFile {
        version: 1,
        algorithm: "SM2-SM3".to_string(),
        dist_id,
        file_name,
        sm3_digest,
        public_key_hex: hex::encode(signing_key.verifying_key().to_sec1_bytes()),
        signature_hex: hex::encode(sig.to_bytes()),
    };

    if let Some(sig_path) = out_sig_path {
        let json = serde_json::to_string_pretty(&envelope).map_err(|e| {
            HyperError::InvalidArgument(format!("Serialize SM2 signature failed: {e}"))
        })?;
        std::fs::write(sig_path, json)?;
    }

    Ok(envelope)
}

/// Encode a 64-byte raw SM2 signature (`r||s` hex) as standard ASN.1 DER
/// `SEQUENCE { INTEGER r, INTEGER s }` for interoperability with OpenSSL / GmSSL.
pub fn signature_hex_to_der(signature_hex: &str) -> HyperResult<Vec<u8>> {
    let raw = hex::decode(signature_hex.trim())
        .map_err(|e| HyperError::InvalidArgument(format!("Invalid SM2 signature hex: {e}")))?;
    if raw.len() != Signature::BYTE_SIZE {
        return Err(HyperError::InvalidArgument(format!(
            "Invalid SM2 signature length: expected {}, got {}",
            Signature::BYTE_SIZE,
            raw.len()
        )));
    }
    fn encode_der_int(bytes: &[u8]) -> Vec<u8> {
        let mut start = 0;
        while start + 1 < bytes.len() && bytes[start] == 0 {
            start += 1;
        }
        let body = &bytes[start..];
        let needs_pad = (body[0] & 0x80) != 0;
        let len = body.len() + usize::from(needs_pad);
        let mut out = Vec::with_capacity(2 + len);
        out.push(0x02); // INTEGER
        out.push(len as u8);
        if needs_pad {
            out.push(0x00);
        }
        out.extend_from_slice(body);
        out
    }
    let r = encode_der_int(&raw[..32]);
    let s = encode_der_int(&raw[32..]);
    let seq_len = r.len() + s.len();
    let mut der = Vec::with_capacity(2 + seq_len);
    der.push(0x30); // SEQUENCE
    der.push(seq_len as u8);
    der.extend_from_slice(&r);
    der.extend_from_slice(&s);
    Ok(der)
}

/// Decode a standard ASN.1 DER SM2 signature (`SEQUENCE { INTEGER r, INTEGER s }`)
/// into a 64-byte raw `r||s` hex string.
pub fn der_to_signature_hex(der: &[u8]) -> HyperResult<String> {
    if der.len() < 8 || der[0] != 0x30 {
        return Err(HyperError::InvalidArgument(
            "Invalid DER SM2 signature: missing SEQUENCE tag".into(),
        ));
    }
    let seq_len = der[1] as usize;
    if 2 + seq_len != der.len() {
        return Err(HyperError::InvalidArgument(
            "Invalid DER SM2 signature: SEQUENCE length mismatch".into(),
        ));
    }
    fn parse_der_int(slice: &[u8]) -> HyperResult<([u8; 32], &[u8])> {
        if slice.len() < 3 || slice[0] != 0x02 {
            return Err(HyperError::InvalidArgument(
                "Invalid DER SM2 signature: missing INTEGER tag".into(),
            ));
        }
        let int_len = slice[1] as usize;
        if 2 + int_len > slice.len() || int_len == 0 {
            return Err(HyperError::InvalidArgument(
                "Invalid DER SM2 signature: INTEGER length out of bounds".into(),
            ));
        }
        let mut body = &slice[2..2 + int_len];
        if body[0] == 0x00 && body.len() > 1 {
            body = &body[1..];
        }
        if body.len() > 32 {
            return Err(HyperError::InvalidArgument(
                "Invalid DER SM2 signature: INTEGER exceeds 32 bytes".into(),
            ));
        }
        let mut out = [0u8; 32];
        out[32 - body.len()..].copy_from_slice(body);
        Ok((out, &slice[2 + int_len..]))
    }
    let (r, rest) = parse_der_int(&der[2..])?;
    let (s, tail) = parse_der_int(rest)?;
    if !tail.is_empty() {
        return Err(HyperError::InvalidArgument(
            "Invalid DER SM2 signature: trailing bytes after INTEGERs".into(),
        ));
    }
    let mut raw = [0u8; 64];
    raw[..32].copy_from_slice(&r);
    raw[32..].copy_from_slice(&s);
    Ok(hex::encode(raw))
}

/// Sign the raw bytes of a file directly using GM/T 0003 SM2-SM3 and output a
/// standard ASN.1 DER signature (compatible with OpenSSL / GmSSL raw verification).
///
/// Unlike [`sign_file_sm2`] (which writes HyperZip's streaming JSON envelope over
/// the file's SM3 hex digest), this signs the raw file bytes directly.
pub fn sign_file_sm2_der(
    target_path: &Path,
    secret_key_hex: &str,
    dist_id: Option<&str>,
    out_sig_path: Option<&Path>,
) -> HyperResult<Vec<u8>> {
    let data = std::fs::read(target_path)?;
    let sig_hex = sm2_sign_bytes(&data, secret_key_hex, dist_id)?;
    let der = signature_hex_to_der(&sig_hex)?;
    if let Some(sig_path) = out_sig_path {
        std::fs::write(sig_path, &der)?;
    }
    Ok(der)
}

/// Verify a standard ASN.1 DER SM2 signature against the raw bytes of a file.
pub fn verify_file_sm2_der(
    target_path: &Path,
    sig_der_path: &Path,
    public_key_hex: &str,
    dist_id: Option<&str>,
) -> HyperResult<bool> {
    let data = std::fs::read(target_path)?;
    let der = std::fs::read(sig_der_path)?;
    let sig_hex = der_to_signature_hex(&der)?;
    sm2_verify_bytes(&data, &sig_hex, public_key_hex, dist_id)
}

/// 读取 `.sm2` 签名信封并验证目标文件。
///
/// 若传入 `expected_public_key_hex`，则强制核对签名信封中的公钥是否与可信公钥一致。
pub fn verify_file_sm2(
    target_path: &Path,
    sig_path: &Path,
    expected_public_key_hex: Option<&str>,
    cancel: Option<&CancelToken>,
) -> HyperResult<Sm2VerifyReport> {
    let raw = std::fs::read_to_string(sig_path)?;
    let env: Sm2SignatureFile = serde_json::from_str(&raw)
        .map_err(|e| HyperError::InvalidArgument(format!("Invalid SM2 signature file: {e}")))?;

    let actual_sm3 = compute_file_hash(target_path, HashAlgorithm::Sm3, cancel)?;

    if let Some(expected_pk) = expected_public_key_hex
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !env.public_key_hex.eq_ignore_ascii_case(expected_pk) {
            return Ok(Sm2VerifyReport {
                ok: false,
                dist_id: env.dist_id,
                public_key_hex: env.public_key_hex,
                expected_sm3: env.sm3_digest,
                actual_sm3,
                error: Some("Public key does not match expected trusted key".to_string()),
            });
        }
    }

    if !actual_sm3.eq_ignore_ascii_case(&env.sm3_digest) {
        return Ok(Sm2VerifyReport {
            ok: false,
            dist_id: env.dist_id,
            public_key_hex: env.public_key_hex,
            expected_sm3: env.sm3_digest,
            actual_sm3,
            error: Some("SM3 digest mismatch (file modified or corrupted)".to_string()),
        });
    }

    let sig_ok = sm2_verify_bytes(
        env.sm3_digest.as_bytes(),
        &env.signature_hex,
        &env.public_key_hex,
        Some(&env.dist_id),
    )?;

    Ok(Sm2VerifyReport {
        ok: sig_ok,
        dist_id: env.dist_id,
        public_key_hex: env.public_key_hex,
        expected_sm3: env.sm3_digest,
        actual_sm3,
        error: if sig_ok {
            None
        } else {
            Some("SM2 cryptographic signature verification failed".to_string())
        },
    })
}
