//! A script as text, as Core's ScriptToAsmStr shows it (user 2026-12-21: "asm und version ergaenzen", Kotia Core
//! shows "asm" beside "hex"): an opcode by its name, a push as its bytes in hex, a push of at most 4 bytes as the
//! number it is (CScriptNum, not minimal). In an input script (`sighash` true) a push that is a strictly encoded
//! signature shows without its last byte and with the sighash type behind it ("[ALL]"), as Core's
//! fAttemptSighashDecode. A push that runs past the end gives "[error]" and ends the text.

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Core's GetOpName
pub fn op_name(op: u8) -> &'static str {
    const NAMES: [&str; 0xbb - 0x61] = [
        "OP_NOP", "OP_VER", "OP_IF", "OP_NOTIF", "OP_VERIF", "OP_VERNOTIF", "OP_ELSE", "OP_ENDIF", "OP_VERIFY", "OP_RETURN",
        "OP_TOALTSTACK", "OP_FROMALTSTACK", "OP_2DROP", "OP_2DUP", "OP_3DUP", "OP_2OVER", "OP_2ROT", "OP_2SWAP", "OP_IFDUP",
        "OP_DEPTH", "OP_DROP", "OP_DUP", "OP_NIP", "OP_OVER", "OP_PICK", "OP_ROLL", "OP_ROT", "OP_SWAP", "OP_TUCK", "OP_CAT",
        "OP_SUBSTR", "OP_LEFT", "OP_RIGHT", "OP_SIZE", "OP_INVERT", "OP_AND", "OP_OR", "OP_XOR", "OP_EQUAL", "OP_EQUALVERIFY",
        "OP_RESERVED1", "OP_RESERVED2", "OP_1ADD", "OP_1SUB", "OP_2MUL", "OP_2DIV", "OP_NEGATE", "OP_ABS", "OP_NOT",
        "OP_0NOTEQUAL", "OP_ADD", "OP_SUB", "OP_MUL", "OP_DIV", "OP_MOD", "OP_LSHIFT", "OP_RSHIFT", "OP_BOOLAND", "OP_BOOLOR",
        "OP_NUMEQUAL", "OP_NUMEQUALVERIFY", "OP_NUMNOTEQUAL", "OP_LESSTHAN", "OP_GREATERTHAN", "OP_LESSTHANOREQUAL",
        "OP_GREATERTHANOREQUAL", "OP_MIN", "OP_MAX", "OP_WITHIN", "OP_RIPEMD160", "OP_SHA1", "OP_SHA256", "OP_HASH160",
        "OP_HASH256", "OP_CODESEPARATOR", "OP_CHECKSIG", "OP_CHECKSIGVERIFY", "OP_CHECKMULTISIG", "OP_CHECKMULTISIGVERIFY",
        "OP_NOP1", "OP_CHECKLOCKTIMEVERIFY", "OP_CHECKSEQUENCEVERIFY", "OP_NOP4", "OP_NOP5", "OP_NOP6", "OP_NOP7", "OP_NOP8",
        "OP_NOP9", "OP_NOP10", "OP_CHECKSIGADD",
    ];
    const NUMS: [&str; 16] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16"];
    match op {
        0x00 => "0",
        0x4c => "OP_PUSHDATA1",
        0x4d => "OP_PUSHDATA2",
        0x4e => "OP_PUSHDATA4",
        0x4f => "-1",
        0x50 => "OP_RESERVED",
        0x51..=0x60 => NUMS[(op - 0x51) as usize],
        0x61..=0xba => NAMES[(op - 0x61) as usize],
        0xff => "OP_INVALIDOPCODE",
        _ => "OP_UNKNOWN",
    }
}

/// CScriptNum of at most 4 bytes, not checked for minimal encoding (little endian, sign in the top bit of the last byte)
fn script_num(b: &[u8]) -> i64 {
    if b.is_empty() {
        return 0;
    }
    let mut v: i64 = 0;
    for (i, x) in b.iter().enumerate() {
        v |= (*x as i64) << (8 * i);
    }
    let last = b[b.len() - 1];
    if last & 0x80 != 0 {
        -(v & !(0x80i64 << (8 * (b.len() - 1))))
    } else {
        v
    }
}

/// Core's IsValidSignatureEncoding (strict DER, with the sighash byte at the end)
fn der_ok(sig: &[u8]) -> bool {
    let n = sig.len();
    if !(9..=73).contains(&n) || sig[0] != 0x30 || sig[1] as usize != n - 3 {
        return false;
    }
    let len_r = sig[3] as usize;
    if 5 + len_r >= n {
        return false;
    }
    let len_s = sig[5 + len_r] as usize;
    if len_r + len_s + 7 != n || sig[2] != 0x02 || len_r == 0 || sig[4] & 0x80 != 0 {
        return false;
    }
    if len_r > 1 && sig[4] == 0 && sig[5] & 0x80 == 0 {
        return false;
    }
    if sig[len_r + 4] != 0x02 || len_s == 0 || sig[len_r + 6] & 0x80 != 0 {
        return false;
    }
    !(len_s > 1 && sig[len_r + 6] == 0 && sig[len_r + 7] & 0x80 == 0)
}

fn sighash_tag(t: u8) -> Option<&'static str> {
    Some(match t {
        0x01 => "[ALL]",
        0x81 => "[ALL|ANYONECANPAY]",
        0x02 => "[NONE]",
        0x82 => "[NONE|ANYONECANPAY]",
        0x03 => "[SINGLE]",
        0x83 => "[SINGLE|ANYONECANPAY]",
        _ => return None,
    })
}

/// The script as text. `sighash`: an input script (signatures show their sighash type).
pub fn asm(s: &[u8], sighash: bool) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let op = s[i];
        i += 1;
        if op <= 0x4e {
            let (len, head) = match op {
                0x4c => (s.get(i).map(|x| *x as usize), 1),
                0x4d => (s.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize), 2),
                0x4e => (s.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize), 4),
                n => (Some(n as usize), 0),
            };
            let Some(len) = len else {
                out.push("[error]".into());
                break;
            };
            i += head;
            let Some(data) = s.get(i..i.saturating_add(len)) else {
                out.push("[error]".into());
                break;
            };
            i += len;
            if op == 0x00 {
                out.push("0".into());
            } else if data.len() <= 4 {
                out.push(script_num(data).to_string());
            } else if sighash && der_ok(data) && sighash_tag(data[data.len() - 1]).is_some() {
                out.push(format!("{}{}", hex(&data[..data.len() - 1]), sighash_tag(data[data.len() - 1]).unwrap()));
            } else {
                out.push(hex(data));
            }
        } else {
            out.push(op_name(op).into());
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn output_scripts_as_core_shows_them() {
        // P2PKH
        assert_eq!(asm(&unhex("76a914dfd88711bf5d20f2ac7049ba28d053a89186ce9288ac"), false),
            "OP_DUP OP_HASH160 dfd88711bf5d20f2ac7049ba28d053a89186ce92 OP_EQUALVERIFY OP_CHECKSIG");
        // P2PK (the Kotia coinstake output from the live check)
        assert_eq!(asm(&unhex("210298274f786c57fa0077bfdcaf8fbc2e7c07e5f189a54719f5d771d6e69351a88eac"), false),
            "0298274f786c57fa0077bfdcaf8fbc2e7c07e5f189a54719f5d771d6e69351a88e OP_CHECKSIG");
        // P2WPKH, P2SH, OP_RETURN with a short push (a number) and a long one
        assert_eq!(asm(&unhex("00140fc4d1bad7a0198599cd69b179c45e494c1e773a"), false), "0 0fc4d1bad7a0198599cd69b179c45e494c1e773a");
        assert_eq!(asm(&unhex("a914929798acf91f1d0f9d27b18dec62a8cccc0b413387"), false), "OP_HASH160 929798acf91f1d0f9d27b18dec62a8cccc0b4133 OP_EQUAL");
        assert_eq!(asm(&unhex("6a04ffffff7f"), false), "OP_RETURN 2147483647");
        assert_eq!(asm(&unhex("6a0281ff"), false), "OP_RETURN -32641");
        assert_eq!(asm(&unhex("6a4c0501020304ff"), false), "OP_RETURN 01020304ff");
        assert_eq!(asm(&unhex("51604f"), false), "1 16 -1");
        assert_eq!(asm(&unhex("6a05010203"), false), "OP_RETURN [error]");
        assert_eq!(asm(&[], false), "");
    }

    #[test]
    fn input_scripts_show_the_sighash_type() {
        // a P2PKH scriptSig: DER signature + SIGHASH_ALL, then the key
        let sig = "3044022047ac8e878352d3ebbde1c94ce3a10d057c24175747116f8288e5d794d12d482f0220217f36a485cae903c713331d877c1f64677e3622ad4010726870540656fe9dcb01";
        let key = "0329a5e8d5f1d1c3e3e2b8f8d6b0c48b0a5c1f1a5a3c2f2e1d0c9b8a7f6e5d4c3b";
        let s = unhex(&format!("47{sig}21{key}"));
        assert_eq!(asm(&s, true), format!("{}[ALL] {key}", &sig[..sig.len() - 2]));
        // as an output script no decoding
        assert_eq!(asm(&s, false), format!("{sig} {key}"));
        // an unknown sighash type stays hex
        let odd = format!("{}05", &sig[..sig.len() - 2]);
        assert_eq!(asm(&unhex(&format!("47{odd}")), true), odd);
    }
}
