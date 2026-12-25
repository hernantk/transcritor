//! Modelos de voz e traducao: lista fixa, download com retomada e conferencia por SHA-256.
//!
//! Esta e a unica parte do programa que usa a internet, e so quando o usuario pede o download.

use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grupo {
    Rapido,
    Preciso,
    Traducao,
}

pub struct Modelo {
    pub arquivo: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
    pub grupo: Grupo,
}

pub const VOZ_RAPIDO: &str = "voz-rapido.gguf";
pub const VOZ_PRECISO: &str = "voz-preciso.gguf";
pub const VOZ_EXTRA: &str = "voz-outros-idiomas.gguf";
pub const TRADUCAO: &str = "traducao.gguf";
/// Vem junto com o programa, em `motores\voz`.
pub const FALA: &str = "deteccao-de-fala.gguf";
pub const IDIOMA: &str = "deteccao-de-idioma.gguf";

include!("lista_modelos.rs");

pub fn pasta() -> PathBuf {
    crate::config::pasta_dados().join("modelos")
}

pub fn existe(m: &Modelo) -> bool {
    std::fs::metadata(pasta().join(m.arquivo)).is_ok_and(|d| d.len() == m.bytes)
}

pub fn grupo_pronto(g: Grupo) -> bool {
    MODELOS.iter().filter(|m| m.grupo == g).all(existe)
}

pub fn bytes_faltando(grupos: &[Grupo]) -> u64 {
    MODELOS.iter().filter(|m| grupos.contains(&m.grupo) && !existe(m)).map(|m| m.bytes).sum()
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ErroBaixar {
    SemInternet,
    SemEspaco,
    SemAcesso,
    Danificado,
    Cancelado,
}

impl ErroBaixar {
    pub fn mensagem(self) -> &'static str {
        match self {
            Self::SemInternet => "Não foi possível baixar. Confira a internet e tente de novo; o download continua de onde parou.",
            Self::SemEspaco => "Não há espaço livre suficiente no disco. Libere espaço e tente de novo.",
            Self::SemAcesso => "O Windows não deixou gravar os arquivos. Confira o antivírus e tente de novo.",
            Self::Danificado => "O arquivo chegou com defeito. Tente baixar de novo.",
            Self::Cancelado => "",
        }
    }
}

/// Baixa o que falta dos grupos pedidos. `progresso(feito, total, bytes_por_segundo)`.
pub fn baixar(grupos: &[Grupo], cancelar: &AtomicBool, mut progresso: impl FnMut(u64, u64, u64)) -> Result<(), ErroBaixar> {
    let dir = pasta();
    std::fs::create_dir_all(&dir).map_err(|_| ErroBaixar::SemAcesso)?;
    let falta: Vec<&Modelo> = MODELOS.iter().filter(|m| grupos.contains(&m.grupo) && !existe(m)).collect();
    let total: u64 = falta.iter().map(|m| m.bytes).sum();
    let ja: u64 = falta.iter().map(|m| tamanho(&parcial(&dir, m))).sum();
    if crate::sistema::espaco_livre(&dir).is_some_and(|l| l < total.saturating_sub(ja) + 200_000_000) {
        return Err(ErroBaixar::SemEspaco);
    }
    let mut antes = 0;
    for m in falta {
        baixar_um(&dir, m, cancelar, &mut |feito, vel| progresso(antes + feito, total, vel))?;
        antes += m.bytes;
    }
    Ok(())
}

fn parcial(dir: &Path, m: &Modelo) -> PathBuf {
    dir.join(format!("{}.{}.parcial", m.arquivo, &m.sha256[..8]))
}

fn tamanho(p: &Path) -> u64 {
    std::fs::metadata(p).map(|d| d.len()).unwrap_or(0)
}

fn agente() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .https_only(true)
        .http_status_as_error(false)
        .user_agent("Transcritor")
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .build()
        .into()
}

fn baixar_um(dir: &Path, m: &Modelo, cancelar: &AtomicBool, progresso: &mut dyn FnMut(u64, u64)) -> Result<(), ErroBaixar> {
    let tmp = parcial(dir, m);
    let mut f = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(&tmp).map_err(|_| ErroBaixar::SemAcesso)?;
    let mut feito = tamanho(&tmp);
    if feito > m.bytes {
        f.set_len(0).map_err(|_| ErroBaixar::SemAcesso)?;
        feito = 0;
    }
    let ag = agente();
    let mut falhas = 0;
    let mut buf = vec![0u8; 1 << 18];
    while feito < m.bytes {
        if cancelar.load(Ordering::Relaxed) {
            return Err(ErroBaixar::Cancelado);
        }
        let antes = feito;
        let r = (|| -> Result<(), Option<ErroBaixar>> {
            let mut resp = ag.get(m.url).header("Range", format!("bytes={feito}-")).call().map_err(|_| None)?;
            match resp.status().as_u16() {
                206 => {}
                200 => feito = 0, // servidor ignorou a retomada: recomeca do zero
                _ => return Err(None),
            }
            f.seek(SeekFrom::Start(feito)).map_err(|_| Some(ErroBaixar::SemAcesso))?;
            f.set_len(feito).map_err(|_| Some(ErroBaixar::SemAcesso))?;
            let mut corpo = resp.body_mut().as_reader();
            let (mut t, mut n0, mut vel) = (Instant::now(), feito, 0);
            loop {
                if cancelar.load(Ordering::Relaxed) {
                    return Err(Some(ErroBaixar::Cancelado));
                }
                let n = corpo.read(&mut buf).map_err(|_| None)?;
                if n == 0 {
                    return Ok(());
                }
                f.write_all(&buf[..n]).map_err(|e| {
                    Some(if e.raw_os_error() == Some(112) { ErroBaixar::SemEspaco } else { ErroBaixar::SemAcesso })
                })?;
                feito += n as u64;
                if feito > m.bytes {
                    return Err(Some(ErroBaixar::Danificado));
                }
                if t.elapsed() > Duration::from_millis(400) {
                    vel = ((feito - n0) as f64 / t.elapsed().as_secs_f64()) as u64;
                    (t, n0) = (Instant::now(), feito);
                    progresso(feito, vel);
                } else if vel == 0 {
                    progresso(feito, 0);
                }
            }
        })();
        if let Err(Some(e)) = r {
            if e == ErroBaixar::Danificado {
                let _ = std::fs::remove_file(&tmp);
            }
            return Err(e);
        }
        // Conexao caiu: insiste, zerando a conta sempre que houve avanco.
        falhas = if feito > antes { 0 } else { falhas + 1 };
        if falhas >= 4 {
            return Err(ErroBaixar::SemInternet);
        }
        if feito < m.bytes {
            std::thread::sleep(Duration::from_secs(1 + falhas));
        }
    }
    drop(f);
    if sha256(&tmp).as_deref() != Some(m.sha256) {
        let _ = std::fs::remove_file(&tmp);
        return Err(ErroBaixar::Danificado);
    }
    std::fs::rename(&tmp, dir.join(m.arquivo)).map_err(|_| ErroBaixar::SemAcesso)?;
    progresso(m.bytes, 0);
    Ok(())
}

pub fn sha256(p: &Path) -> Option<String> {
    let mut f = File::open(p).ok()?;
    let mut h = Sha256::new();
    let mut b = vec![0u8; 1 << 20];
    loop {
        match f.read(&mut b).ok()? {
            0 => break,
            n => h.update(&b[..n]),
        }
    }
    Some(h.finalize().iter().map(|x| format!("{x:02x}")).collect())
}
