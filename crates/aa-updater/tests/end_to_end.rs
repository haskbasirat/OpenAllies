//! Loopback HTTP end-to-end integration tests for `aa-updater`.
//!
//! Spawns an in-process `TcpListener` serving a signed Schema 2 feed, `.sig`, and ZIP archive,
//! and exercises check -> download -> verify -> apply -> report -> cleanup via injected `FeedConfig`.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::thread;
use std::time::Duration;

use crc32fast::Hasher as Crc32Hasher;
use flate2::Compression;
use flate2::write::DeflateEncoder;
use sha2::{Digest, Sha256};

use aa_updater::{
    ApplyOptions, FeedConfig, HttpError, UpdateOutcome, UpdaterError, check_for_updates,
    curl_available, download_and_apply, download_update, encode_base64, platform_id,
    sha256_bytes_hex,
};

// Throwaway synthetic RSA-2048 test key (split into 64-char hex lines for public-hygiene rules).
const TEST_N_HEX: &str = concat!(
    "a6ab8c1e1b3f4bdd36792af6349218a4dc7d4b14b40d8aeea3f0667d9f12fdd1",
    "7d70e4c45b982b6c5bf551dc5d094e2856d9c26db21a71f1e04dce667187e91a",
    "0bbd50a015dd3e3759006b2ef1de5d4b7b920c28d5e48350759a068914b029c9",
    "670674351c70d72ce7f35b1b1991718bac2ab5b4a12907d9c55e2cb4dc108561",
    "7358200cfa49b8af906d852232cd57fee809165681e6bdc1fc310019f112f23d",
    "efa686ea9f985d128cf87c5b4efe3d29532e9715bc076a95b75f6b43c51bdfc5",
    "103e2feb424bf3e09c159712a7a352403360b21b498b6f171e2de1c99ace785c",
    "b3a25073dbd53a942cc4ea34554ec6f8adc64d24b83139c13dc75cc47032637b",
);
const TEST_D_HEX: &str = concat!(
    "79afdc408af23ec88722165ce5eb18f51d4a994bc75defe6e668f9db940e00a5",
    "3829f9cce77705953adab4e6e84287fee9d259a34f9b014070dd3dea0bd00840",
    "0cfc2ee682b022e1b4289b190e5ca4cf1cac7816447c6fe789c5682a23a1af10",
    "ae18c73593cb4b3f2d26bf88dcb5152abe0bfcd8a1a5dc6682348cfd8b82c06e",
    "44d3221b1b3919f1774a0461e1ac9cb0a178253ddd6e653790a1750db18295f2",
    "c007d7235908d3eb4cdcb8f34576c6ab5d6c326839ff7217ba346068c20a3b24",
    "ae054cae4eaca69fd18fee299bdbc8a530c98ecdae15f845f24f83fc0e6303a5",
    "9c9582fe09714e2eb78ca625514a8ead6ea57e4023aeb7aeacf577655e007491",
);
const TEST_E: [u8; 3] = [0x01, 0x00, 0x01];

const DIGEST_INFO_SHA256: [u8; 19] = [
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

fn decode_hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn sign_test_data(data: &[u8]) -> String {
    let n = decode_hex(TEST_N_HEX);
    let d = decode_hex(TEST_D_HEX);
    let digest = Sha256::digest(data);
    let k = n.len();
    let ps_len = k - DIGEST_INFO_SHA256.len() - digest.len() - 3;
    let mut em = Vec::with_capacity(k);
    em.push(0x00);
    em.push(0x01);
    em.resize(2 + ps_len, 0xff);
    em.push(0x00);
    em.extend_from_slice(&DIGEST_INFO_SHA256);
    em.extend_from_slice(&digest);
    let sig = modpow_be(&em, &d, &n);
    format!("{}\n", encode_base64(&sig))
}

fn write_test_public_key_xml(path: &Path) {
    let n_b64 = encode_base64(&decode_hex(TEST_N_HEX));
    let e_b64 = encode_base64(&TEST_E);
    let xml = format!(
        "<keys>\n<RSAKeyValue><Modulus>{n_b64}</Modulus><Exponent>{e_b64}</Exponent></RSAKeyValue>\n</keys>\n"
    );
    fs::write(path, xml).unwrap();
}

// Minimal Montgomery modpow for synthetic test signing (private to tests).
fn modpow_be(base_be: &[u8], exp_be: &[u8], mod_be: &[u8]) -> Vec<u8> {
    let n = limbs_from_be(mod_be);
    let k = n.len();
    let mut base = limbs_from_be(base_be);
    base.resize(k, 0);

    let mut inv = 1u64;
    for _ in 0..6 {
        inv = inv.wrapping_mul(2u64.wrapping_sub(n[0].wrapping_mul(inv)));
    }
    let n0_inv = inv.wrapping_neg();

    let mut x = vec![0u64; k];
    x[0] = 1;
    for _ in 0..(64 * k) {
        double_mod(&mut x, &n);
    }
    let r_mod_n = x.clone();
    for _ in 0..(64 * k) {
        double_mod(&mut x, &n);
    }
    let r2_mod_n = x;

    let mut scratch = vec![0u64; k + 2];
    let mut base_m = vec![0u64; k];
    mont_mul(&base, &r2_mod_n, &n, n0_inv, &mut base_m, &mut scratch);

    let mut acc = r_mod_n;
    let mut next = vec![0u64; k];
    let mut started = false;
    for &byte in exp_be {
        for bit in (0..8).rev() {
            let one = ((byte >> bit) & 1) != 0;
            if !started {
                if one {
                    acc.copy_from_slice(&base_m);
                    started = true;
                }
                continue;
            }
            mont_mul(&acc, &acc, &n, n0_inv, &mut next, &mut scratch);
            std::mem::swap(&mut acc, &mut next);
            if one {
                mont_mul(&acc, &base_m, &n, n0_inv, &mut next, &mut scratch);
                std::mem::swap(&mut acc, &mut next);
            }
        }
    }

    let mut one_l = vec![0u64; k];
    one_l[0] = 1;
    let mut res = vec![0u64; k];
    mont_mul(&acc, &one_l, &n, n0_inv, &mut res, &mut scratch);

    let mut out = vec![0u8; mod_be.len()];
    for (i, byte) in out.iter_mut().rev().enumerate() {
        if i / 8 < res.len() {
            *byte = ((res[i / 8] >> ((i % 8) * 8)) & 0xff) as u8;
        }
    }
    out
}

fn limbs_from_be(bytes: &[u8]) -> Vec<u64> {
    let first = bytes.iter().position(|&b| b != 0).unwrap_or(bytes.len());
    let trimmed = &bytes[first..];
    let mut limbs = vec![0u64; trimmed.len().div_ceil(8)];
    for (i, &b) in trimmed.iter().rev().enumerate() {
        limbs[i / 8] |= (b as u64) << ((i % 8) * 8);
    }
    limbs
}

fn cmp_limbs(a: &[u64], b: &[u64]) -> Ordering {
    for i in (0..a.len()).rev() {
        match a[i].cmp(&b[i]) {
            Ordering::Equal => continue,
            o => return o,
        }
    }
    Ordering::Equal
}

fn sub_assign(a: &mut [u64], b: &[u64]) {
    let mut borrow = 0u64;
    for i in 0..a.len() {
        let (d1, b1) = a[i].overflowing_sub(b[i]);
        let (d2, b2) = d1.overflowing_sub(borrow);
        a[i] = d2;
        borrow = (b1 as u64) + (b2 as u64);
    }
}

fn double_mod(x: &mut [u64], n: &[u64]) {
    let mut carry = 0u64;
    for limb in x.iter_mut() {
        let next = *limb >> 63;
        *limb = (*limb << 1) | carry;
        carry = next;
    }
    if carry != 0 || cmp_limbs(x, n) != Ordering::Less {
        sub_assign(x, n);
    }
}

fn mont_mul(a: &[u64], b: &[u64], n: &[u64], n0_inv: u64, out: &mut [u64], t: &mut [u64]) {
    let k = n.len();
    t[..k + 2].fill(0);
    for &ai_u64 in a.iter().take(k) {
        let ai = ai_u64 as u128;
        let mut carry = 0u128;
        for j in 0..k {
            let prod = ai * (b[j] as u128) + (t[j] as u128) + carry;
            t[j] = prod as u64;
            carry = prod >> 64;
        }
        let sum = (t[k] as u128) + carry;
        t[k] = sum as u64;
        t[k + 1] = (sum >> 64) as u64;

        let m = t[0].wrapping_mul(n0_inv) as u128;
        let mut carry = ((t[0] as u128) + m * (n[0] as u128)) >> 64;
        for j in 1..k {
            let prod = (t[j] as u128) + m * (n[j] as u128) + carry;
            t[j - 1] = prod as u64;
            carry = prod >> 64;
        }
        let sum = (t[k] as u128) + carry;
        t[k - 1] = sum as u64;
        t[k] = t[k + 1] + ((sum >> 64) as u64);
        t[k + 1] = 0;
    }
    out[..k].copy_from_slice(&t[..k]);
    if t[k] != 0 || cmp_limbs(out, n) != Ordering::Less {
        sub_assign(out, n);
    }
}

fn build_zip(files: &[(&str, &[u8], bool, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for &(name, data, deflate, unix_mode) in files {
        let offset = out.len() as u32;
        let mut crc_h = Crc32Hasher::new();
        crc_h.update(data);
        let crc = crc_h.finalize();
        let (method, payload): (u16, Vec<u8>) = if deflate {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).unwrap();
            (8, enc.finish().unwrap())
        } else {
            (0, data.to_vec())
        };
        let nb = name.as_bytes();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(&payload);

        cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        cd.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0x0800u16.to_le_bytes());
        cd.extend_from_slice(&method.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&(unix_mode << 16).to_le_bytes());
        cd.extend_from_slice(&offset.to_le_bytes());
        cd.extend_from_slice(nb);
    }
    let cd_offset = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

enum RouteBody {
    Immediate(Vec<u8>),
    /// Streams `chunks` chunks of `chunk_size` bytes with `delay` between chunks (for cancel tests).
    Slow {
        chunk_size: usize,
        chunks: usize,
        delay: Duration,
    },
}

struct LoopbackServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl LoopbackServer {
    fn start(routes: HashMap<String, RouteBody>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let routes = Arc::new(routes);

        let handle = thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_clone.load(AtomicOrdering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else { break };
                let routes = Arc::clone(&routes);
                let stop_req = Arc::clone(&stop_clone);
                thread::spawn(move || handle_client(stream, &routes, &stop_req));
            }
        });

        Self {
            port,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

impl Drop for LoopbackServer {
    fn drop(&mut self) {
        self.stop.store(true, AtomicOrdering::Relaxed);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn handle_client(
    mut stream: TcpStream,
    routes: &HashMap<String, RouteBody>,
    stop: &AtomicBool,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut req_buf = [0u8; 4096];
    let Ok(n) = stream.read(&mut req_buf) else {
        return;
    };
    if n == 0 {
        return;
    }
    let req_str = String::from_utf8_lossy(&req_buf[..n]);
    let Some(first_line) = req_str.lines().next() else {
        return;
    };
    let path = first_line.split_whitespace().nth(1).unwrap_or("/");

    match routes.get(path) {
        Some(RouteBody::Immediate(body)) => {
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(body);
        }
        Some(RouteBody::Slow {
            chunk_size,
            chunks,
            delay,
        }) => {
            let total = chunk_size * chunks;
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
            );
            if stream.write_all(hdr.as_bytes()).is_err() {
                return;
            }
            let chunk = vec![b'Z'; *chunk_size];
            for _ in 0..*chunks {
                if stop.load(AtomicOrdering::Relaxed) {
                    return;
                }
                if stream.write_all(&chunk).is_err() {
                    return;
                }
                let _ = stream.flush();
                thread::sleep(*delay);
            }
        }
        None => {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
            );
        }
    }
}

fn test_root(label: &str) -> PathBuf {
    let base = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("dev24-try")
        .join("aa-updater-tests")
        .join(format!("{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    base
}

#[test]
fn loopback_end_to_end_check_download_verify_apply() {
    if !curl_available() {
        eprintln!("skipping loopback curl end-to-end test: system curl not available");
        return;
    }

    let root = test_root("e2e-happy");
    let install = root.join("install");
    fs::create_dir_all(install.join("saves")).unwrap();
    fs::create_dir_all(install.join("reconstruction")).unwrap();
    fs::create_dir_all(install.join("assets-cache")).unwrap();
    fs::create_dir_all(install.join("eos")).unwrap();
    fs::create_dir_all(install.join("data")).unwrap();

    // Pre-existing install + protected user/EOS files.
    fs::write(install.join("data").join("version.txt"), b"0.43.0").unwrap();
    fs::write(install.join("saves").join("slot1.sav"), b"my-save").unwrap();
    fs::write(install.join("launcher-settings.txt"), b"check_updates=1\nvsync=0\n").unwrap();
    fs::write(install.join("reconstruction").join("orig.txt"), b"orig").unwrap();
    fs::write(install.join("assets-cache").join("mesh.bin"), b"cache").unwrap();
    fs::write(install.join("eos").join("openallies-ids.txt"), b"PRODUCT_ID=demo\n").unwrap();
    fs::write(install.join("EOSSDK-Win64-Shipping.dll"), b"sdk-runtime").unwrap();

    let key_path = root.join("test-public-key.xml");
    write_test_public_key_xml(&key_path);

    // Build a valid ZIP archive with internal manifest.json.
    let new_ver_file = b"0.44.0-dev";
    let new_script = b"#!/bin/sh\necho OpenAllies 0.44.0\n";
    let manifest_json = serde_json::json!({
        "files": {
            "data/version.txt": sha256_bytes_hex(new_ver_file),
            "launch.sh": sha256_bytes_hex(new_script),
        }
    })
    .to_string();

    let zip_bytes = build_zip(&[
        ("data/version.txt", new_ver_file, true, 0o100_644),
        ("launch.sh", new_script, false, 0o100_755),
        ("manifest.json", manifest_json.as_bytes(), true, 0o100_644),
    ]);
    let zip_sha256 = sha256_bytes_hex(&zip_bytes);

    let plat = platform_id();
    let placeholder_server = TcpListener::bind("127.0.0.1:0").unwrap();
    drop(placeholder_server);

    // Two-step route setup: bind server first via a small closure? Simpler: build feed after port known
    // by starting server with empty map? Better: bind listener directly via LoopbackServer::start_with_port!
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let zip_url = format!("http://127.0.0.1:{port}/files/openallies-0.44.0.zip");
    let notes_url = format!("http://127.0.0.1:{port}/releases#dev44");

    let feed_bytes = serde_json::json!({
        "schema": 2,
        "product": "openallies",
        "channel": "stable",
        "updated": "2026-12-19T18:00:00Z",
        "latest": {
            "build": 44,
            "version": "0.44.0",
            "name": "Development 44",
            "released": "2026-12-19",
            "reference_game": "1.0.5.16",
            "notes": ["Cross-platform signed auto-updater"],
            "notes_url": notes_url,
            "downloads": {
                plat: {
                    "url": zip_url,
                    "name": "openallies-0.44.0.zip",
                    "size": zip_bytes.len() as u64,
                    "sha256": zip_sha256,
                }
            }
        }
    })
    .to_string()
    .into_bytes();

    let sig_b64 = sign_test_data(&feed_bytes);

    // Tampered signature route (1 bit flipped in feed vs sig).
    let mut bad_feed = feed_bytes.clone();
    bad_feed[10] ^= 0x01;

    // Tampered archive route (valid signed feed, wrong bytes served at archive URL).
    let mut bad_zip = zip_bytes.clone();
    bad_zip[0] ^= 0xff;
    let tampered_feed_bytes = serde_json::json!({
        "schema": 2,
        "product": "openallies",
        "channel": "stable",
        "updated": "2026-12-19T18:00:00Z",
        "latest": {
            "build": 44,
            "version": "0.44.0",
            "name": "Development 44",
            "released": "2026-12-19",
            "downloads": {
                plat: {
                    "url": format!("http://127.0.0.1:{port}/files/bad.zip"),
                    "name": "bad.zip",
                    "size": zip_bytes.len() as u64,
                    "sha256": zip_sha256,
                }
            }
        }
    })
    .to_string()
    .into_bytes();
    let tampered_sig_b64 = sign_test_data(&tampered_feed_bytes);

    let mut routes = HashMap::new();
    routes.insert("/updates/openallies.json".to_string(), RouteBody::Immediate(feed_bytes));
    routes.insert(
        "/updates/openallies.json.sig".to_string(),
        RouteBody::Immediate(sig_b64.clone().into_bytes()),
    );
    routes.insert("/files/openallies-0.44.0.zip".to_string(), RouteBody::Immediate(zip_bytes));
    routes.insert("/updates/bad-sig.json".to_string(), RouteBody::Immediate(bad_feed));
    routes.insert(
        "/updates/bad-sig.json.sig".to_string(),
        RouteBody::Immediate(sig_b64.into_bytes()),
    );
    routes.insert(
        "/updates/tampered-zip.json".to_string(),
        RouteBody::Immediate(tampered_feed_bytes),
    );
    routes.insert(
        "/updates/tampered-zip.json.sig".to_string(),
        RouteBody::Immediate(tampered_sig_b64.into_bytes()),
    );
    routes.insert("/files/bad.zip".to_string(), RouteBody::Immediate(bad_zip));

    let stop = Arc::new(AtomicBool::new(false));
    let stop_clone = Arc::clone(&stop);
    let routes = Arc::new(routes);
    let server_handle = thread::spawn(move || {
        for stream in listener.incoming() {
            if stop_clone.load(AtomicOrdering::Relaxed) {
                break;
            }
            let Ok(stream) = stream else { break };
            let routes = Arc::clone(&routes);
            let stop_req = Arc::clone(&stop_clone);
            thread::spawn(move || handle_client(stream, &routes, &stop_req));
        }
    });

    // 1. Happy path: check -> download -> verify -> apply.
    let cfg = FeedConfig::for_loopback_test(
        format!("http://127.0.0.1:{port}/updates/openallies.json"),
        &key_path,
    )
    .unwrap()
    .with_current(43, "0.43.0")
    .with_platform(plat);

    let outcome = check_for_updates(&cfg);
    let info = match outcome {
        UpdateOutcome::Available(info) => info,
        other => panic!("expected Available, got {other:?}"),
    };
    assert_eq!(info.build, 44);
    assert_eq!(info.version, "0.44.0");
    assert_eq!(info.notes, vec!["Cross-platform signed auto-updater"]);

    let mut progress_events = Vec::new();
    let report = download_and_apply(
        &cfg,
        &info,
        &install,
        &ApplyOptions::default(),
        None,
        |p| progress_events.push(p),
    )
    .expect("download_and_apply should succeed");

    assert!(!progress_events.is_empty());
    assert_eq!(
        progress_events.last().unwrap().downloaded_bytes,
        info.asset.as_ref().unwrap().size
    );
    assert!(report.manifest_verified);
    assert!(report.report_path.is_file());
    assert!(!install.join("update-temp").exists());

    // New/updated files applied.
    assert_eq!(fs::read(install.join("data").join("version.txt")).unwrap(), new_ver_file);
    assert_eq!(fs::read(install.join("launch.sh")).unwrap(), new_script);

    // Protected files completely untouched.
    assert_eq!(fs::read(install.join("saves").join("slot1.sav")).unwrap(), b"my-save");
    assert_eq!(
        fs::read(install.join("launcher-settings.txt")).unwrap(),
        b"check_updates=1\nvsync=0\n"
    );
    assert_eq!(fs::read(install.join("reconstruction").join("orig.txt")).unwrap(), b"orig");
    assert_eq!(fs::read(install.join("assets-cache").join("mesh.bin")).unwrap(), b"cache");
    assert_eq!(
        fs::read(install.join("eos").join("openallies-ids.txt")).unwrap(),
        b"PRODUCT_ID=demo\n"
    );
    assert_eq!(
        fs::read(install.join("EOSSDK-Win64-Shipping.dll")).unwrap(),
        b"sdk-runtime"
    );

    // 2. Tampered signature must return NotVerified.
    let bad_sig_cfg = FeedConfig::for_loopback_test(
        format!("http://127.0.0.1:{port}/updates/bad-sig.json"),
        &key_path,
    )
    .unwrap()
    .with_current(43, "0.43.0")
    .with_platform(plat);
    assert!(matches!(
        check_for_updates(&bad_sig_cfg),
        UpdateOutcome::NotVerified(_)
    ));

    // 3. Tampered archive bytes must fail SHA-256 verification and delete the file.
    let tampered_cfg = FeedConfig::for_loopback_test(
        format!("http://127.0.0.1:{port}/updates/tampered-zip.json"),
        &key_path,
    )
    .unwrap()
    .with_current(43, "0.43.0")
    .with_platform(plat);
    let tampered_info = match check_for_updates(&tampered_cfg) {
        UpdateOutcome::Available(i) => i,
        other => panic!("expected Available for tampered-zip feed, got {other:?}"),
    };
    let err = download_and_apply(
        &tampered_cfg,
        &tampered_info,
        &install,
        &ApplyOptions::default(),
        None,
        |_| {},
    )
    .unwrap_err();
    assert!(matches!(err, UpdaterError::Http(HttpError::HashMismatch { .. })));
    assert!(!install.join("update-temp").join("download").join("bad.zip").exists());

    // 4. Test key file containing `<D>` must be rejected with NotVerified.
    let priv_key_path = root.join("bad-private-key.xml");
    fs::write(
        &priv_key_path,
        "<RSAKeyValue><Modulus>AQAB</Modulus><Exponent>AQAB</Exponent><D>AQAB</D></RSAKeyValue>",
    )
    .unwrap();
    let priv_cfg = FeedConfig::for_loopback_test(
        format!("http://127.0.0.1:{port}/updates/openallies.json"),
        &priv_key_path,
    )
    .unwrap();
    assert!(matches!(
        check_for_updates(&priv_cfg),
        UpdateOutcome::NotVerified(_)
    ));

    stop.store(true, AtomicOrdering::Relaxed);
    let _ = TcpStream::connect(("127.0.0.1", port));
    let _ = server_handle.join();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn loopback_download_cancellation_kills_curl_and_deletes_partial() {
    if !curl_available() {
        eprintln!("skipping loopback curl cancel test: system curl not available");
        return;
    }

    let mut routes = HashMap::new();
    routes.insert(
        "/slow.zip".to_string(),
        RouteBody::Slow {
            chunk_size: 4096,
            chunks: 50,
            delay: Duration::from_millis(80),
        },
    );
    let server = LoopbackServer::start(routes);

    let root = test_root("e2e-cancel");
    let key_path = root.join("key.xml");
    write_test_public_key_xml(&key_path);

    let cfg = FeedConfig::for_loopback_test(server.url("/feed.json"), &key_path).unwrap();
    let asset = aa_updater::DownloadAsset {
        url: server.url("/slow.zip"),
        name: "slow.zip".to_string(),
        size: 4096 * 50,
        sha256: "a".repeat(64),
    };
    let dest = root.join("slow.zip");
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_trigger = Arc::clone(&cancel);

    let killer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        cancel_trigger.store(true, AtomicOrdering::Relaxed);
    });

    let err = download_update(&cfg, &asset, &dest, Some(&cancel), |_| {}).unwrap_err();
    let _ = killer.join();

    assert!(matches!(err, UpdaterError::Http(HttpError::Cancelled)));
    assert!(!dest.exists(), "partial cancelled file must be deleted");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn loopback_enforces_feed_size_cap_and_download_size_mismatch() {
    if !curl_available() {
        eprintln!("skipping loopback curl size-cap test: system curl not available");
        return;
    }

    let mut routes = HashMap::new();
    // Feed larger than MAX_FEED_BYTES (256 KiB).
    routes.insert(
        "/huge-feed.json".to_string(),
        RouteBody::Immediate(vec![b' '; (aa_updater::MAX_FEED_BYTES as usize) + 1024]),
    );
    routes.insert(
        "/short.zip".to_string(),
        RouteBody::Immediate(b"too-short".to_vec()),
    );
    let server = LoopbackServer::start(routes);

    let root = test_root("e2e-caps");
    let key_path = root.join("key.xml");
    write_test_public_key_xml(&key_path);

    // 1. Oversized feed must fail cleanly.
    let huge_cfg = FeedConfig::for_loopback_test(server.url("/huge-feed.json"), &key_path).unwrap();
    assert!(matches!(
        check_for_updates(&huge_cfg),
        UpdateOutcome::Failed(_)
    ));

    // 2. Download whose actual size differs from feed's declared size must fail and delete file.
    let asset = aa_updater::DownloadAsset {
        url: server.url("/short.zip"),
        name: "short.zip".to_string(),
        size: 1024,
        sha256: sha256_bytes_hex(b"too-short"),
    };
    let dest = root.join("short.zip");
    let err = download_update(&huge_cfg, &asset, &dest, None, |_| {}).unwrap_err();
    assert!(matches!(
        err,
        UpdaterError::Http(HttpError::SizeMismatch {
            expected: 1024,
            actual: 9
        })
    ));
    assert!(!dest.exists());

    let _ = fs::remove_dir_all(&root);
}
