//! Vigia as pastas onde ficam os audios que o usuario baixa do WhatsApp: a pasta interna do WhatsApp para Windows
//! e a de Downloads. So olha nomes de arquivos novos; o que ja estava la antes nao entra.

use crate::audio;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::*;

/// Identifica um audio pelo conteudo: compartilhar um audio faz o WhatsApp gravar um arquivo e o Transcritor receber outro igual.
pub type Impressao = [u8; 32];

/// Tamanho mais as duas pontas do arquivo: basta para reconhecer uma copia, e nao demora em arquivos grandes.
pub fn impressao(p: &Path) -> std::io::Result<Impressao> {
    const PONTA: u64 = 64 * 1024;
    let mut f = File::open(p)?;
    let n = f.metadata()?.len();
    let mut h = Sha256::new();
    h.update(n.to_le_bytes());
    let mut b = Vec::new();
    f.by_ref().take(PONTA).read_to_end(&mut b)?;
    if n > PONTA {
        f.seek(SeekFrom::Start(n.saturating_sub(PONTA).max(PONTA)))?;
        f.take(PONTA).read_to_end(&mut b)?;
    }
    h.update(&b);
    Ok(h.finalize().into())
}

#[derive(Clone, Copy, PartialEq)]
enum Onde {
    WhatsApp,
    Downloads,
}

/// Videos ficam de fora, embora o programa os aceite quando o usuario escolhe. Em Downloads, so vale o que tem nome
/// dado pelo WhatsApp, para nao transcrever qualquer musica baixada.
fn interessa(nome: &str, onde: Onde) -> bool {
    let nome = nome.to_lowercase();
    let ext = nome.rsplit_once('.').map_or("", |(_, e)| e);
    audio::EXTENSOES.contains(&ext)
        && !["mp4", "webm", "3gp"].contains(&ext)
        && (onde == Onde::WhatsApp || ["whatsapp ", "ptt-", "aud-"].iter().any(|c| nome.starts_with(c)))
}

/// TRANSCRITOR_VIGIAR troca as duas pastas nos testes, na ordem WhatsApp;Downloads.
fn pastas() -> Vec<(PathBuf, Onde)> {
    if let Some(v) = std::env::var_os("TRANSCRITOR_VIGIAR") {
        return std::env::split_paths(&v).zip([Onde::WhatsApp, Onde::Downloads]).collect();
    }
    let mut v = Vec::new();
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        let p = r"Packages\5319275A.WhatsAppDesktop_cv1g1gvanyjgm\LocalState\sessions";
        v.push((PathBuf::from(l).join(p), Onde::WhatsApp));
    }
    v.extend(crate::sistema::pasta_downloads().map(|p| (p, Onde::Downloads)));
    v
}

/// `achou` e chamado em outra thread, com o arquivo ja completo.
pub fn iniciar(achou: impl Fn(PathBuf, Impressao) + Send + Sync + 'static) {
    let achou = Arc::new(achou);
    for (pasta, onde) in pastas() {
        let achou = achou.clone();
        std::thread::spawn(move || loop {
            // Erro: a pasta nao existe (WhatsApp ausente ou desconectado) ou foi apagada. Tenta de novo depois.
            let _ = acompanhar(&pasta, onde, &achou);
            std::thread::sleep(Duration::from_secs(30));
        });
    }
}

fn acompanhar<F: Fn(PathBuf, Impressao) + Send + Sync + 'static>(pasta: &Path, onde: Onde, achou: &Arc<F>) -> std::io::Result<()> {
    let dir = std::fs::OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY.0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(pasta)?;
    // u32 para o alinhamento que o Windows exige.
    let mut b = vec![0u32; 16 * 1024];
    loop {
        let mut n = 0u32;
        // SAFETY: chamada sincrona; `dir` e `b` vivem ate ela voltar.
        unsafe {
            ReadDirectoryChangesW(
                HANDLE(dir.as_raw_handle()), b.as_mut_ptr() as *mut _, (b.len() * 4) as u32, onde == Onde::WhatsApp,
                FILE_NOTIFY_CHANGE_FILE_NAME, Some(&mut n), None, None,
            )?;
        }
        // SAFETY: o Windows preencheu `n` bytes do vetor.
        let bytes = unsafe { std::slice::from_raw_parts(b.as_ptr() as *const u8, n as usize) };
        for nome in novos(bytes) {
            let p = pasta.join(nome);
            if !interessa(&p.file_name().unwrap_or_default().to_string_lossy(), onde) {
                continue;
            }
            let achou = achou.clone();
            std::thread::spawn(move || {
                if let Some(i) = esperar(&p, Duration::from_secs(300)) {
                    achou(p, i);
                }
            });
        }
    }
}

/// Nomes criados, ou renomeados para o nome definitivo, em uma resposta de ReadDirectoryChangesW.
fn novos(b: &[u8]) -> Vec<String> {
    let u32_em = |i: usize| b.get(i..i + 4).map_or(0, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
    let (mut v, mut i) = (Vec::new(), 0);
    while i + 12 <= b.len() {
        let (proximo, acao, n) = (u32_em(i) as usize, u32_em(i + 4), u32_em(i + 8) as usize);
        if [FILE_ACTION_ADDED.0, FILE_ACTION_RENAMED_NEW_NAME.0].contains(&acao) {
            let nome: Vec<u16> =
                b.get(i + 12..i + 12 + n).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            v.push(String::from_utf16_lossy(&nome));
        }
        if proximo == 0 {
            break;
        }
        i += proximo;
    }
    v
}

/// Espera quem grava terminar: arquivo com conteudo, sem crescer e sem ninguem com ele aberto para gravar.
fn esperar(p: &Path, limite: Duration) -> Option<Impressao> {
    let t0 = Instant::now();
    let mut antes = 0;
    while t0.elapsed() < limite {
        std::thread::sleep(Duration::from_millis(200));
        // Sumiu: era temporario ou foi renomeado, e o nome novo chega em outro aviso.
        let n = std::fs::metadata(p).ok()?.len();
        let livre = || std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(p).is_ok();
        if n > 0 && n == antes && livre() {
            return impressao(p).ok();
        }
        antes = n;
    }
    None
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::io::Write;
    use std::sync::mpsc::channel;

    #[test]
    fn escolhe_so_audios() {
        for n in ["WhatsApp Ptt 2026-12-24 at 17.49.18.ogg", "WhatsApp Audio 2026-12-19 at 19.04.31.mpeg", "PTT-20261224-WA0001.opus"] {
            assert!(interessa(n, Onde::Downloads) && interessa(n, Onde::WhatsApp), "{n}");
        }
        assert!(interessa("palestra.mp3", Onde::WhatsApp));
        assert!(!interessa("palestra.mp3", Onde::Downloads));
        for n in ["WhatsApp Video 2026-11-07 at 17.32.45.mp4", "WhatsApp Image 2026-12-25 at 01.47.35.jpeg", "whatsapp ogg", "WhatsApp Ptt.ogg.crdownload"] {
            assert!(!interessa(n, Onde::Downloads) && !interessa(n, Onde::WhatsApp), "{n}");
        }
    }

    #[test]
    fn impressao_reconhece_copia_e_distingue_o_meio_do_tamanho() {
        let d = std::env::temp_dir().join(format!("transcritor_impressao_{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let grava = |n: &str, b: &[u8]| {
            std::fs::write(d.join(n), b).unwrap();
            impressao(&d.join(n)).unwrap()
        };
        let mut b = vec![7u8; 200_000];
        let a = grava("a", &b);
        assert_eq!(a, grava("copia", &b));
        *b.last_mut().unwrap() = 8;
        assert_ne!(a, grava("fim", &b));
        assert_ne!(grava("curto", b"abc"), grava("curto2", b"abd"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn avisa_so_do_arquivo_novo_e_completo() {
        let d = std::env::temp_dir().join(format!("transcritor_vigia_{}", std::process::id()));
        let semana = d.join("ABC").join("transfers").join("2026-52");
        std::fs::create_dir_all(&semana).unwrap();
        std::fs::write(semana.join("antigo.ogg"), "antigo").unwrap();
        let (tx, rx) = channel();
        let (pasta, achou) = (d.clone(), Arc::new(move |p: PathBuf, i| tx.send((p, i)).unwrap_or(())));
        std::thread::spawn(move || acompanhar(&pasta, Onde::WhatsApp, &achou));
        std::thread::sleep(Duration::from_millis(400));
        std::fs::write(semana.join("foto.jpeg"), "foto").unwrap();
        // Grava em duas partes, com uma pausa maior que o intervalo de conferencia.
        let novo = semana.join("áudio novo.ogg");
        let mut f = File::create(&novo).unwrap();
        f.write_all(b"parte 1").unwrap();
        std::thread::sleep(Duration::from_millis(900));
        assert!(rx.try_recv().is_err(), "avisou antes de terminar");
        f.write_all(b" parte 2").unwrap();
        drop(f);
        let (p, i) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((p.clone(), i), (novo.clone(), impressao(&novo).unwrap()));
        // Navegador: baixa com outro nome e renomeia no fim.
        std::fs::write(semana.join("b.ogg.crdownload"), "b").unwrap();
        std::fs::rename(semana.join("b.ogg.crdownload"), semana.join("b.ogg")).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap().0, semana.join("b.ogg"));
        assert!(rx.recv_timeout(Duration::from_millis(900)).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
