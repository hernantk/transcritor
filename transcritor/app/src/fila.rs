//! Fila de audios: uma thread cuida de decodificar, reconhecer e traduzir, um audio por vez e em ordem.

use crate::audio::{self, ErroAudio};
use crate::config::{Config, Modo};
use crate::modelos::{self, Grupo};
use crate::motor::{FalhaMotor, Motor};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub struct Pedido {
    pub id: i64,
    pub fonte: Fonte,
    /// "auto" ou o codigo escolhido em "Refazer".
    pub idioma: String,
}

pub enum Fonte {
    Arquivo(PathBuf),
    /// Som do microfone em 16 kHz mono. Passa na frente dos arquivos.
    Ditado(Vec<f32>),
}

#[derive(Debug, Clone, Default)]
pub struct Resultado {
    pub texto: String,
    pub original: String,
    pub idioma: String,
    pub duracao_ms: i64,
    pub tempo_ms: i64,
    /// Observacao mostrada ao usuario, como a falta do pacote de traducao.
    pub nota: String,
}

pub enum Evento {
    Comecou { id: i64 },
    Andamento { id: i64, texto: &'static str },
    Texto { id: i64, texto: String, original: bool, progresso: f32 },
    Pronto { id: i64, r: Resultado },
    Falhou { id: i64, mensagem: String },
    Cancelado { id: i64 },
    /// Descricao de onde o reconhecimento esta rodando, para a tela de ajustes.
    Motor(String),
}

impl Evento {
    pub fn id(&self) -> Option<i64> {
        match self {
            Evento::Comecou { id }
            | Evento::Andamento { id, .. }
            | Evento::Texto { id, .. }
            | Evento::Pronto { id, .. }
            | Evento::Falhou { id, .. }
            | Evento::Cancelado { id } => Some(*id),
            Evento::Motor(_) => None,
        }
    }
}

struct Interno {
    pedidos: VecDeque<Pedido>,
    config: Config,
    encerrar: bool,
    preparar: bool,
    /// Abrir o motor de voz mesmo com "Manter pronto" desligado.
    aquecer: bool,
}

pub struct Fila {
    dentro: Mutex<Interno>,
    sinal: Condvar,
    /// Audio que deve ser interrompido; -1 = nenhum.
    cancelar: AtomicI64,
    avisar: Box<dyn Fn(Evento) + Send + Sync>,
}

enum Fim {
    Pronto(Resultado),
    Cancelado,
    Erro(&'static str),
    /// O motor caiu ou nao abriu.
    Motor(FalhaMotor),
}

pub const SEM_FALA: &str = "Não encontramos fala neste áudio.";
const ERRO_MODELO: &str = "Os arquivos de reconhecimento estão com defeito. Apague a pasta de modelos e baixe de novo.";
const ERRO_GERAL: &str = "Não foi possível transcrever este áudio. Tente de novo; se continuar, reinicie o programa.";

fn mensagem(e: ErroAudio) -> &'static str {
    match e {
        ErroAudio::NaoEncontrado => "O arquivo não existe mais ou mudou de lugar.",
        ErroAudio::SemAcesso => "Não foi possível abrir o arquivo. Ele pode estar em uso por outro programa.",
        ErroAudio::Vazio => "Este arquivo está vazio. Baixe o áudio de novo e tente outra vez.",
        ErroAudio::Formato => "Este arquivo não é um áudio que o programa consiga abrir, ou está danificado.",
        ErroAudio::Longo => "Este áudio é longo demais. O limite é de 6 horas.",
    }
}

impl Fila {
    pub fn nova(config: Config, avisar: Box<dyn Fn(Evento) + Send + Sync>) -> Arc<Fila> {
        let f = Arc::new(Fila {
            dentro: Mutex::new(Interno { pedidos: VecDeque::new(), config, encerrar: false, preparar: false, aquecer: false }),
            sinal: Condvar::new(),
            cancelar: AtomicI64::new(-1),
            avisar,
        });
        let g = f.clone();
        std::thread::Builder::new().name("fila".into()).spawn(move || Operario::novo(g).laco()).expect("thread da fila");
        f
    }

    pub fn adicionar(&self, p: Pedido) {
        por_na_fila(&mut self.dentro.lock().unwrap().pedidos, p);
        self.sinal.notify_all();
    }

    /// Abre o motor de voz enquanto o usuario ainda esta ditando.
    pub fn aquecer(&self) {
        let mut d = self.dentro.lock().unwrap();
        d.preparar = true;
        d.aquecer = true;
        self.sinal.notify_all();
    }

    /// Tira da fila de espera ou interrompe, se ja estiver sendo processado.
    pub fn cancelar(&self, id: i64) {
        let mut d = self.dentro.lock().unwrap();
        let antes = d.pedidos.len();
        d.pedidos.retain(|p| p.id != id);
        if d.pedidos.len() == antes {
            self.cancelar.store(id, Ordering::SeqCst);
        }
    }

    pub fn configurar(&self, c: Config) {
        let mut d = self.dentro.lock().unwrap();
        d.config = c;
        d.preparar = true;
        self.sinal.notify_all();
    }

    pub fn encerrar(&self) {
        self.dentro.lock().unwrap().encerrar = true;
        self.sinal.notify_all();
    }

    fn config(&self) -> Config {
        self.dentro.lock().unwrap().config.clone()
    }
    fn encerrando(&self) -> bool {
        self.dentro.lock().unwrap().encerrar
    }
}

/// Um ditado entra antes dos arquivos e depois dos ditados que ja esperam.
fn por_na_fila(pedidos: &mut VecDeque<Pedido>, p: Pedido) {
    let n = match p.fonte {
        Fonte::Arquivo(_) => pedidos.len(),
        Fonte::Ditado(_) => pedidos.iter().take_while(|p| matches!(p.fonte, Fonte::Ditado(_))).count(),
    };
    pedidos.insert(n, p);
}

struct Operario {
    fila: Arc<Fila>,
    voz: Option<(Motor, Modo, bool)>,
    tradutor: Option<Motor>,
    abrindo_tradutor: Option<Receiver<Result<Motor, FalhaMotor>>>,
    /// Depois de uma queda com a placa de video, o resto da sessao usa o processador.
    gpu_falhou: bool,
    gpu_falhou_traducao: bool,
    uso_voz: Instant,
    uso_traducao: Instant,
    trabalho: i64,
}

impl Operario {
    fn novo(fila: Arc<Fila>) -> Self {
        Operario {
            fila,
            voz: None,
            tradutor: None,
            abrindo_tradutor: None,
            gpu_falhou: false,
            gpu_falhou_traducao: false,
            uso_voz: Instant::now(),
            uso_traducao: Instant::now(),
            trabalho: 0,
        }
    }

    fn laco(mut self) {
        loop {
            let (pedido, preparar) = {
                let mut d = self.fila.dentro.lock().unwrap();
                loop {
                    if d.encerrar {
                        return;
                    }
                    if let Some(p) = d.pedidos.pop_front() {
                        // Um cancelamento antigo nao pode atingir o proximo audio.
                        self.fila.cancelar.store(-1, Ordering::SeqCst);
                        break (Some(p), false);
                    }
                    if std::mem::take(&mut d.preparar) {
                        break (None, true);
                    }
                    let (g, tempo) = self.fila.sinal.wait_timeout(d, Duration::from_secs(5)).unwrap();
                    d = g;
                    if tempo.timed_out() {
                        break (None, false);
                    }
                }
            };
            match pedido {
                Some(p) => self.atender(p),
                None if preparar => self.preparar(),
                None => self.descarregar_ociosos(),
            }
        }
    }

    fn preparar(&mut self) {
        let c = self.fila.config();
        let aquecer = std::mem::take(&mut self.fila.dentro.lock().unwrap().aquecer);
        self.gpu_falhou &= c.usar_gpu;
        self.gpu_falhou_traducao &= c.usar_gpu;
        if self.voz.as_ref().is_some_and(|v| (v.1, v.2) != self.desejado(&c)) {
            self.voz = None;
        }
        if (c.manter_carregado || aquecer) && self.modo_disponivel(&c).is_some() {
            let _ = self.garantir_voz(-2);
        } else {
            self.descarregar_ociosos();
        }
    }

    fn descarregar_ociosos(&mut self) {
        let manter = self.fila.config().manter_carregado;
        if !manter && self.voz.is_some() && self.uso_voz.elapsed() > Duration::from_secs(20) {
            self.voz = None;
        }
        let limite = if manter { 300 } else { 20 };
        if self.uso_traducao.elapsed() > Duration::from_secs(limite) {
            self.tradutor = None;
            self.abrindo_tradutor = None;
        }
    }

    /// O modo Preciso so vale depois de baixado; ate la, usa o Rapido.
    fn modo_disponivel(&self, c: &Config) -> Option<Modo> {
        if c.modo == Modo::Preciso && modelos::grupo_pronto(Grupo::Preciso) {
            Some(Modo::Preciso)
        } else if modelos::grupo_pronto(Grupo::Rapido) {
            Some(Modo::Rapido)
        } else {
            None
        }
    }

    fn desejado(&self, c: &Config) -> (Modo, bool) {
        (self.modo_disponivel(c).unwrap_or_default(), !c.usar_gpu || self.gpu_falhou)
    }

    fn garantir_voz(&mut self, id: i64) -> Result<(), FalhaMotor> {
        let c = self.fila.config();
        let alvo = self.desejado(&c);
        if let Some(v) = &mut self.voz {
            if (v.1, v.2) == alvo && v.0.vivo() {
                return Ok(());
            }
        }
        self.voz = None;
        let dir = crate::config::pasta_programa().join("motores").join("voz");
        let pm = modelos::pasta();
        let args = [
            ("--voz", pm.join(if alvo.0 == Modo::Preciso { modelos::VOZ_PRECISO } else { modelos::VOZ_RAPIDO })),
            ("--extra", if modelos::grupo_pronto(Grupo::Traducao) { pm.join(modelos::VOZ_EXTRA) } else { PathBuf::new() }),
            ("--vad", dir.join(modelos::FALA)),
            ("--idioma", dir.join(modelos::IDIOMA)),
        ];
        let fila = self.fila.clone();
        let continuar = move || !fila.encerrando() && fila.cancelar.load(Ordering::SeqCst) != id;
        let m = Motor::iniciar(&dir.join("motor-voz.exe"), &args, alvo.1, continuar)?;
        (self.fila.avisar)(Evento::Motor(if m.gpu {
            format!("Em uso: {}.", m.dispositivo)
        } else if c.usar_gpu {
            "Em uso: processador. Este computador não tem uma placa de vídeo compatível.".into()
        } else {
            "Desligada: tudo é feito pelo processador.".into()
        }));
        self.voz = Some((m, alvo.0, alvo.1));
        self.uso_voz = Instant::now();
        Ok(())
    }

    fn cancelado(&self, id: i64) -> bool {
        self.fila.cancelar.load(Ordering::SeqCst) == id || self.fila.encerrando()
    }

    fn atender(&mut self, mut p: Pedido) {
        let t0 = Instant::now();
        (self.fila.avisar)(Evento::Comecou { id: p.id });
        let som = match &mut p.fonte {
            Fonte::Arquivo(a) => audio::decodificar(a),
            Fonte::Ditado(v) => Ok(audio::normalizar(std::mem::take(v))),
        };
        let pcm = match som {
            Ok(a) => a,
            Err(e) => return (self.fila.avisar)(Evento::Falhou { id: p.id, mensagem: mensagem(e).into() }),
        };
        let mut fim = self.reconhecer(&p, &pcm);
        if let Fim::Motor(_) = fim {
            // Motor caiu: tenta mais uma vez, agora sem a placa de video.
            self.voz = None;
            self.gpu_falhou = true;
            fim = self.reconhecer(&p, &pcm);
        }
        let ev = match fim {
            Fim::Pronto(mut r) => {
                r.duracao_ms = pcm.len() as i64 * 1000 / audio::HZ as i64;
                r.tempo_ms = t0.elapsed().as_millis() as i64;
                Evento::Pronto { id: p.id, r }
            }
            Fim::Cancelado => Evento::Cancelado { id: p.id },
            Fim::Erro(m) => Evento::Falhou { id: p.id, mensagem: m.into() },
            Fim::Motor(FalhaMotor::Modelo) => Evento::Falhou { id: p.id, mensagem: ERRO_MODELO.into() },
            Fim::Motor(FalhaMotor::Ausente) => Evento::Falhou {
                id: p.id,
                mensagem: "Falta uma parte do programa. Instale o Transcritor de novo.".into(),
            },
            Fim::Motor(FalhaMotor::Caiu) => {
                self.voz = None;
                Evento::Falhou { id: p.id, mensagem: ERRO_GERAL.into() }
            }
        };
        (self.fila.avisar)(ev);
        self.uso_voz = Instant::now();
    }

    fn reconhecer(&mut self, p: &Pedido, pcm: &[f32]) -> Fim {
        let avisar = |e| (self.fila.avisar)(e);
        if self.voz.is_none() {
            avisar(Evento::Andamento { id: p.id, texto: "Preparando…" });
        }
        if let Err(e) = self.garantir_voz(p.id) {
            return if self.cancelado(p.id) { Fim::Cancelado } else { Fim::Motor(e) };
        }
        (self.fila.avisar)(Evento::Andamento { id: p.id, texto: "Transcrevendo…" });
        self.trabalho += 1;
        let trab = self.trabalho;
        let seg = match self.voz.as_ref().map(|v| v.1) {
            Some(Modo::Preciso) => 28,
            _ => 14,
        };
        // SAFETY: f32 pode ser lido como bytes; o Windows em x64 e little-endian, como o motor espera.
        let bytes = unsafe { std::slice::from_raw_parts(pcm.as_ptr() as *const u8, std::mem::size_of_val(pcm)) };
        if let Err(e) = self.voz.as_mut().unwrap().0.trabalho(trab, &format!("{}:{seg}", p.idioma), bytes) {
            return Fim::Motor(e);
        }

        let mut texto = String::new();
        let (mut som, mut prob, mut fim_ms) = (String::new(), 0f32, 0i64);
        let mut pediu_cancelar = false;
        let mut ultimo = Instant::now();
        // Sem nenhuma resposta por muito tempo, o motor travou (driver de video, por exemplo).
        let limite = Duration::from_secs(90 + pcm.len() as u64 / audio::HZ as u64 / 4);
        loop {
            if !pediu_cancelar && self.cancelado(p.id) {
                self.voz.as_mut().unwrap().0.cancelar(trab);
                pediu_cancelar = true;
                ultimo = Instant::now();
            }
            let c = match self.voz.as_mut().unwrap().0.resposta(Duration::from_millis(40)) {
                Ok(Some(c)) => c,
                Ok(None) if ultimo.elapsed() < if pediu_cancelar { Duration::from_secs(5) } else { limite } => continue,
                _ if pediu_cancelar => {
                    self.voz = None;
                    return Fim::Cancelado;
                }
                Ok(None) => return Fim::Motor(FalhaMotor::Caiu),
                Err(e) => return Fim::Motor(e),
            };
            ultimo = Instant::now();
            if c.len() < 2 || c[1] != trab.to_string() {
                continue;
            }
            match c[0].as_str() {
                "IDIOMA" => {
                    som = c.get(2).cloned().unwrap_or_default();
                    prob = c.get(3).and_then(|x| x.parse().ok()).unwrap_or(0.0);
                    // Adianta a carga do tradutor enquanto a voz ainda esta sendo reconhecida.
                    if som != "pt" && prob >= 0.8 {
                        self.adiantar_tradutor();
                    }
                }
                "PARTE" if c.len() >= 6 => {
                    let ini: i64 = c[2].parse().unwrap_or(0);
                    let t = limpar(&c[5]);
                    if !t.is_empty() {
                        if !texto.is_empty() {
                            // Pausa longa vira paragrafo.
                            texto.push_str(if ini - fim_ms > 2000 { "\n\n" } else { " " });
                        }
                        texto.push_str(&t);
                    }
                    fim_ms = c[3].parse().unwrap_or(ini);
                    let progresso = c[4].parse().unwrap_or(0.0);
                    (self.fila.avisar)(Evento::Texto { id: p.id, texto: texto.clone(), original: false, progresso });
                }
                "FIM" => break,
                "CANCELADO" => return Fim::Cancelado,
                "VAZIO" => return Fim::Erro(SEM_FALA),
                "ERRO" if c.get(2).is_some_and(|x| x == "idioma_sem_modelo") => {
                    return Fim::Erro("Para este idioma, instale a tradução em Ajustes.")
                }
                "ERRO" => return Fim::Motor(FalhaMotor::Caiu),
                _ => {}
            }
        }
        if !texto.chars().any(char::is_alphanumeric) {
            return Fim::Erro(SEM_FALA);
        }
        let idioma = if p.idioma == "auto" { crate::idioma::decidir(&som, prob, &texto) } else { p.idioma.clone() };
        if idioma == "pt" {
            // O modelo escreve "Huh?" quando ouve um "Hã?" solto entre pausas.
            let texto = texto.replace("Huh?", "Hã?");
            return Fim::Pronto(Resultado { texto, idioma, ..Default::default() });
        }
        if !modelos::grupo_pronto(Grupo::Traducao) {
            let nota = "Texto no idioma original. Para traduzir, instale a tradução em Ajustes.".into();
            return Fim::Pronto(Resultado { original: texto.clone(), texto, idioma, nota, ..Default::default() });
        }
        (self.fila.avisar)(Evento::Texto { id: p.id, texto: texto.clone(), original: true, progresso: 0.0 });
        (self.fila.avisar)(Evento::Andamento { id: p.id, texto: "Traduzindo para o português…" });
        let mut t = self.traduzir(p.id, &texto);
        if let Err(Fim::Motor(_)) = t {
            self.tradutor = None;
            self.gpu_falhou_traducao = true;
            t = self.traduzir(p.id, &texto);
        }
        match t {
            Ok(pt) => Fim::Pronto(Resultado { texto: pt, original: texto, idioma, ..Default::default() }),
            Err(Fim::Motor(_)) => {
                self.tradutor = None;
                let nota = "Não foi possível traduzir. O texto está no idioma original.".into();
                Fim::Pronto(Resultado { original: texto.clone(), texto, idioma, nota, ..Default::default() })
            }
            Err(f) => f,
        }
    }

    fn adiantar_tradutor(&mut self) {
        if self.abrindo_tradutor.is_some() || !modelos::grupo_pronto(Grupo::Traducao) {
            return;
        }
        if self.tradutor.as_mut().is_some_and(|t| t.vivo()) {
            return;
        }
        self.tradutor = None;
        let so_cpu = !self.fila.config().usar_gpu || self.gpu_falhou || self.gpu_falhou_traducao
            // Sem placa dedicada, o motor de voz ja escolheu o processador: o tradutor acompanha.
            || self.voz.as_ref().is_some_and(|v| !v.0.gpu);
        let (tx, rx) = std::sync::mpsc::channel();
        let fila = self.fila.clone();
        std::thread::spawn(move || {
            let exe = crate::config::pasta_programa().join("motores").join("traducao").join("motor-traducao.exe");
            let args = [("--modelo", modelos::pasta().join(modelos::TRADUCAO))];
            let _ = tx.send(Motor::iniciar(Path::new(&exe), &args, so_cpu, move || !fila.encerrando()));
        });
        self.abrindo_tradutor = Some(rx);
    }

    fn traduzir(&mut self, id: i64, texto: &str) -> Result<String, Fim> {
        self.uso_traducao = Instant::now();
        self.adiantar_tradutor();
        while let Some(rx) = &self.abrindo_tradutor {
            if self.cancelado(id) {
                return Err(Fim::Cancelado);
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(r) => {
                    self.abrindo_tradutor = None;
                    self.tradutor = Some(r.map_err(Fim::Motor)?);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => {
                    self.abrindo_tradutor = None;
                    return Err(Fim::Motor(FalhaMotor::Caiu));
                }
            }
        }
        self.trabalho += 1;
        let trab = self.trabalho;
        let Some(m) = self.tradutor.as_mut() else { return Err(Fim::Motor(FalhaMotor::Caiu)) };
        m.trabalho(trab, "t", texto.as_bytes()).map_err(Fim::Motor)?;
        let mut saida = String::new();
        let (mut ultimo, mut mostrado) = (Instant::now(), Instant::now());
        let mut pediu_cancelar = false;
        loop {
            if !pediu_cancelar && self.cancelado(id) {
                self.tradutor.as_mut().unwrap().cancelar(trab);
                pediu_cancelar = true;
                ultimo = Instant::now();
            }
            let c = match self.tradutor.as_mut().unwrap().resposta(Duration::from_millis(40)) {
                Ok(Some(c)) => c,
                Ok(None) if ultimo.elapsed() < Duration::from_secs(if pediu_cancelar { 5 } else { 90 }) => continue,
                _ if pediu_cancelar => {
                    self.tradutor = None;
                    return Err(Fim::Cancelado);
                }
                Ok(None) => return Err(Fim::Motor(FalhaMotor::Caiu)),
                Err(e) => return Err(Fim::Motor(e)),
            };
            ultimo = Instant::now();
            if c.len() < 2 || c[1] != trab.to_string() {
                continue;
            }
            match c[0].as_str() {
                "PARTE" => {
                    saida.push_str(c.get(2).map_or("", |s| s.as_str()));
                    // Atualiza a tela no maximo ~12 vezes por segundo.
                    if mostrado.elapsed() > Duration::from_millis(80) {
                        mostrado = Instant::now();
                        let progresso = (saida.len() as f32 / texto.len().max(1) as f32).min(0.98);
                        (self.fila.avisar)(Evento::Texto { id, texto: saida.clone(), original: false, progresso });
                    }
                }
                "FIM" => break,
                "CANCELADO" => return Err(Fim::Cancelado),
                "ERRO" => return Err(Fim::Motor(FalhaMotor::Caiu)),
                _ => {}
            }
        }
        self.uso_traducao = Instant::now();
        let saida = saida.trim().to_string();
        if saida.is_empty() {
            return Err(Fim::Motor(FalhaMotor::Caiu));
        }
        Ok(saida)
    }
}

/// Tira marcas de direcao de texto e espacos sobrando que o reconhecedor as vezes devolve.
fn limpar(t: &str) -> String {
    t.chars()
        .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{feff}' | '\u{fffd}'))
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn ditado_passa_na_frente_dos_arquivos() {
        let mut f = VecDeque::new();
        let arquivo = |id| Pedido { id, fonte: Fonte::Arquivo("a.ogg".into()), idioma: "auto".into() };
        let ditado = |id| Pedido { id, fonte: Fonte::Ditado(Vec::new()), idioma: "pt".into() };
        for p in [arquivo(1), arquivo(2), ditado(3), ditado(4), arquivo(5)] {
            por_na_fila(&mut f, p);
        }
        assert_eq!(f.iter().map(|p| p.id).collect::<Vec<_>>(), [3, 4, 1, 2, 5]);
    }
}
