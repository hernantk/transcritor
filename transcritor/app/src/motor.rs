//! Processos de voz e de traducao: iniciar, conversar e encerrar.
//!
//! O protocolo esta descrito em `motores/comum/protocolo.h`. Cada motor roda em processo proprio,
//! dentro de um "job" do Windows: se o aplicativo fechar ou cair, os motores somem junto.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL: u32 = 0x0000_4000;

#[derive(Debug, Clone, PartialEq)]
pub enum FalhaMotor {
    /// O executavel do motor nao existe ou nao pode ser iniciado.
    Ausente,
    /// O motor iniciou, mas nao conseguiu carregar o modelo.
    Modelo,
    /// O processo terminou ou parou de responder.
    Caiu,
}

pub struct Motor {
    filho: Child,
    entrada: ChildStdin,
    linhas: Receiver<Vec<String>>,
    pub gpu: bool,
    pub dispositivo: String,
    pub carga_ms: u128,
}

impl Motor {
    /// Inicia o motor e espera o modelo carregar. `continuar` permite desistir no meio da espera.
    pub fn iniciar(exe: &Path, args: &[(&str, PathBuf)], so_cpu: bool, continuar: impl Fn() -> bool) -> Result<Motor, FalhaMotor> {
        let t0 = Instant::now();
        let mut c = Command::new(exe);
        for (nome, valor) in args {
            c.arg(nome).arg(valor);
        }
        if so_cpu {
            c.arg("--cpu");
        }
        c.current_dir(exe.parent().unwrap_or(Path::new(".")))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL);
        let mut filho = c.spawn().map_err(|_| FalhaMotor::Ausente)?;
        prender(&filho);
        let entrada = filho.stdin.take().ok_or(FalhaMotor::Caiu)?;
        let saida = filho.stdout.take().ok_or(FalhaMotor::Caiu)?;
        let (tx, linhas) = channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(saida);
            let mut b = Vec::new();
            while matches!(r.read_until(b'\n', &mut b), Ok(n) if n > 0) {
                let l = String::from_utf8_lossy(&b);
                let campos = l.trim_end_matches(['\n', '\r']).split('\t').map(desescapar).collect();
                if tx.send(campos).is_err() {
                    break;
                }
                b.clear();
            }
        });
        let mut m = Motor { filho, entrada, linhas, gpu: false, dispositivo: String::new(), carga_ms: 0 };
        // A primeira carga na GPU compila programas do driver e pode demorar; depois disso leva ~1 s.
        while t0.elapsed() < Duration::from_secs(180) && continuar() {
            match m.linhas.recv_timeout(Duration::from_millis(100)) {
                Ok(c) if c[0] == "PRONTO" => {
                    m.gpu = c.get(1).is_some_and(|k| k != "cpu");
                    m.dispositivo = c.get(2).cloned().unwrap_or_default();
                    m.carga_ms = t0.elapsed().as_millis();
                    return Ok(m);
                }
                Ok(c) if c[0] == "FALHA" => return Err(FalhaMotor::Modelo),
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        Err(FalhaMotor::Caiu)
    }

    pub fn trabalho(&mut self, id: i64, opcao: &str, dados: &[u8]) -> Result<(), FalhaMotor> {
        self.entrada
            .write_all(format!("T {id} {opcao} {}\n", dados.len()).as_bytes())
            .and_then(|_| self.entrada.write_all(dados))
            .and_then(|_| self.entrada.flush())
            .map_err(|_| FalhaMotor::Caiu)
    }

    pub fn cancelar(&mut self, id: i64) {
        let _ = self.entrada.write_all(format!("C {id}\n").as_bytes()).and_then(|_| self.entrada.flush());
    }

    /// Proxima resposta; `None` quando ainda nao ha nada.
    pub fn resposta(&mut self, espera: Duration) -> Result<Option<Vec<String>>, FalhaMotor> {
        match self.linhas.recv_timeout(espera) {
            Ok(c) => Ok(Some(c)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(FalhaMotor::Caiu),
        }
    }

    pub fn vivo(&mut self) -> bool {
        matches!(self.filho.try_wait(), Ok(None))
    }
}

impl Drop for Motor {
    fn drop(&mut self) {
        let _ = self.filho.kill();
        let _ = self.filho.wait();
    }
}

fn desescapar(s: &str) -> String {
    let mut r = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            r.push(c);
            continue;
        }
        match it.next() {
            Some('n') => r.push('\n'),
            Some('t') => r.push('\t'),
            Some(o) => r.push(o),
            None => {}
        }
    }
    r
}

/// Prende o processo a um job que encerra tudo junto com o aplicativo.
fn prender(filho: &Child) {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::*;
    static JOB: OnceLock<isize> = OnceLock::new();
    // SAFETY: o job vive ate o fim do processo; as estruturas sao validas durante as chamadas.
    unsafe {
        let job = *JOB.get_or_init(|| {
            let Ok(j) = CreateJobObjectW(None, None) else { return 0 };
            let mut i = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                j,
                JobObjectExtendedLimitInformation,
                &i as *const _ as *const _,
                std::mem::size_of_val(&i) as u32,
            );
            j.0 as isize
        });
        if job != 0 {
            let _ = AssignProcessToJobObject(HANDLE(job as *mut _), HANDLE(filho.as_raw_handle()));
        }
    }
}

#[cfg(test)]
mod testes {
    #[test]
    fn desescapa_o_protocolo() {
        assert_eq!(super::desescapar(r"a\nb\tc\\n"), "a\nb\tc\\n");
        assert_eq!(super::desescapar("fim\\"), "fim");
    }
}
