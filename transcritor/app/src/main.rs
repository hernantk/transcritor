#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod balao;
mod config;
mod ditado;
mod fila;
mod historico;
mod idioma;
mod microfone;
mod modelos;
mod motor;
mod notificacao;
#[cfg(feature = "teste")]
mod roteiro;
mod sistema;
mod vigia;

use config::{Config, Modo};
use fila::{Evento, Fila, Fonte, Pedido, Resultado};
use historico::{Historico, Registro};
use modelos::Grupo;
use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
use slint::{CloseRequestResponse, ComponentHandle, Model, ModelRc, SharedString, Timer, VecModel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

slint::include_modules!();

/// Um audio da lista "Áudios".
struct Item {
    id: i64,
    arquivo: PathBuf,
    nome: String,
    situacao: Situacao,
    detalhe: String,
    progresso: f32,
    andamento: String,
    falha: String,
    texto: String,
    original: String,
    info: String,
    /// Registro correspondente no historico; 0 = nenhum.
    registro: i64,
    /// Chegou pela vigia: avisa por notificacao, sem abrir a janela.
    sozinho: bool,
}

struct Estado {
    janela: Janela,
    bandeja: Bandeja,
    fila: Arc<Fila>,
    config: Config,
    historico: Option<Historico>,
    itens: Vec<Item>,
    /// Ditados em andamento e a janela em que cada texto vai entrar. Nao aparecem na lista de audios.
    ditados: Vec<(i64, isize)>,
    lista: Rc<VecModel<ItemFila>>,
    registros: Vec<Registro>,
    lista_hist: Rc<VecModel<ItemHistorico>>,
    proximo_id: i64,
    /// O painel acompanha o audio em processamento ate o usuario abrir outro.
    seguir: bool,
    /// Arquivos que acabaram de chegar e ainda nao entraram na fila.
    chegando: Vec<PathBuf>,
    espera_chegada: Timer,
    espera_aviso: Timer,
    /// Audios que entraram ha pouco, para nao repetir o que chega por dois caminhos.
    vistos: Vec<(vigia::Impressao, Instant, i64)>,
    /// Textos ja copiados automaticamente nesta rodada da fila.
    copiados: Vec<String>,
    parar_download: Arc<AtomicBool>,
}

thread_local! {
    static ESTADO: RefCell<Option<Estado>> = const { RefCell::new(None) };
}

/// Acesso ao estado, sempre na thread da interface.
fn com<R>(f: impl FnOnce(&mut Estado) -> R) -> Option<R> {
    ESTADO.with(|e| e.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Executa na thread da interface, a partir de qualquer thread.
fn na_interface(f: impl FnOnce(&mut Estado) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        com(f);
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--encerrar") {
        return sistema::encerrar_aberta();
    }
    let escondido = args.iter().any(|a| a == "--bandeja");
    let arquivos: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .filter(|a| !a.to_string_lossy().starts_with("--"))
        .map(|a| std::path::absolute(&a).unwrap_or(a))
        .collect();
    if !sistema::primeira_instancia() {
        if !escondido {
            sistema::enviar_para_aberta(&arquivos);
        }
        return;
    }
    if let Err(e) = abrir(escondido, arquivos) {
        let _ = std::fs::write(config::pasta_dados().join("erro.txt"), e.to_string());
        std::process::exit(1);
    }
}

fn abrir(escondido: bool, arquivos: Vec<PathBuf>) -> Result<(), slint::PlatformError> {
    let dados = config::pasta_dados();
    let config = Config::ler(&dados);
    config::limpar_recebidos(&dados);
    slint::BackendSelector::new().backend_name("winit".into()).renderer_name("software".into()).select()?;

    let janela = Janela::new()?;
    let bandeja = Bandeja::new()?;
    janela.window().set_size(slint::LogicalSize::new(config.largura.clamp(700.0, 4000.0), config.altura.clamp(460.0, 3000.0)));

    let fila = Fila::nova(config.clone(), Box::new(|e| na_interface(move |s| s.evento(e))));
    let lista = Rc::new(VecModel::<ItemFila>::default());
    let lista_hist = Rc::new(VecModel::<ItemHistorico>::default());
    let app = janela.global::<App>();
    app.set_fila(ModelRc::from(lista.clone()));
    app.set_historico(ModelRc::from(lista_hist.clone()));
    app.set_versao(env!("CARGO_PKG_VERSION").into());
    app.set_atalhos(textos(sistema::ATALHOS.iter().map(|a| a.0)));
    app.set_idiomas(textos(idioma::ESCOLHAS.iter().map(|c| idioma::nome(c))));
    app.set_preciso(config.modo == Modo::Preciso);
    app.set_manter(config.manter_carregado);
    app.set_copiar_sozinho(config.copiar_sozinho);
    app.set_vigiar(config.vigiar);
    app.set_usar_gpu(config.usar_gpu);
    app.set_tema(config.tema);
    app.set_atalho(config.atalho.clamp(0, sistema::ATALHOS.len() as i32 - 1));
    app.set_teclas_ditado(textos(sistema::TECLAS_DITADO.iter().map(|a| a.0)));
    app.set_ditado(config.ditado.clamp(0, sistema::TECLAS_DITADO.len() as i32 - 1));
    app.set_com_windows(sistema::inicia_com_windows());
    app.set_motor("Deixa tudo bem mais rápido quando há uma placa compatível.".into());
    pintar(&janela, config.tema);

    let estado = Estado {
        janela: janela.clone_strong(),
        bandeja: bandeja.clone_strong(),
        fila: fila.clone(),
        historico: Historico::abrir(&dados.join("historico.db")).ok(),
        itens: Vec::new(),
        ditados: Vec::new(),
        lista,
        registros: Vec::new(),
        lista_hist,
        proximo_id: 1,
        seguir: true,
        chegando: Vec::new(),
        espera_chegada: Timer::default(),
        espera_aviso: Timer::default(),
        vistos: Vec::new(),
        copiados: Vec::new(),
        parar_download: Arc::new(AtomicBool::new(false)),
        config,
    };
    ESTADO.with(|e| *e.borrow_mut() = Some(estado));
    com(|s| s.atualizar_pacotes());
    ligar(&janela, &bandeja);

    sistema::iniciar(Box::new(|a| {
        if let sistema::Aviso::Ditado(tecla) = a {
            // Sem passar pela interface, para o microfone abrir o quanto antes.
            ditado::gravar(tecla, |pcm, alvo| na_interface(move |s| s.ditar(pcm, alvo)));
            return na_interface(|s| s.fila.aquecer());
        }
        let _ = slint::invoke_from_event_loop(move || match a {
            sistema::Aviso::Atalho => alternar_janela(),
            sistema::Aviso::Ditado(_) => {}
            sistema::Aviso::Sair => {
                let _ = slint::quit_event_loop();
            }
            sistema::Aviso::Abrir(v) => {
                config::limpar_recebidos(&config::pasta_dados());
                mostrar_janela();
                com(|s| s.chegaram(v, 350));
            }
        });
    }));
    com(|s| {
        if !sistema::definir_atalho(s.config.atalho) {
            s.janela.global::<App>().set_atalho_erro(ATALHO_OCUPADO.into());
        }
        if !sistema::definir_ditado(s.config.ditado) {
            s.janela.global::<App>().set_ditado_erro(ATALHO_OCUPADO.into());
        }
        s.chegaram(arquivos, 350);
    });
    vigia::iniciar(|p, i| na_interface(move |s| s.chegou_sozinho(p, i)));

    if !escondido {
        mostrar_janela();
        medir_abertura();
    }
    // Sem a barra de tarefas (Explorador reiniciando), o programa segue so com a janela.
    let _ = bandeja.show();
    #[cfg(feature = "teste")]
    roteiro::iniciar();
    // Carrega o modelo logo depois de a janela aparecer, para nao atrasar a abertura.
    let f = fila.clone();
    Timer::single_shot(Duration::from_millis(if escondido { 1500 } else { 60 }), move || {
        com(|s| f.configurar(s.config.clone()));
    });
    slint::run_event_loop_until_quit()?;
    fila.encerrar();
    notificacao::limpar();
    com(|s| s.guardar_tamanho());
    Ok(())
}

const ATALHO_OCUPADO: &str = "Esta combinação já é usada por outro programa. Escolha outra.";

fn textos<'a>(it: impl Iterator<Item = &'a str>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(it.map(SharedString::from).collect::<Vec<_>>()))
}

/// Liga os comandos da interface ao estado.
fn ligar(janela: &Janela, bandeja: &Bandeja) {
    let app = janela.global::<App>();
    app.on_escolher(|| {
        // A janela do Windows bloqueia: fica em outra thread para a interface continuar viva.
        std::thread::spawn(|| {
            let v = sistema::escolher_arquivos();
            na_interface(move |s| s.chegaram(v, 0));
        });
    });
    app.on_colar(colar);
    app.on_copiar(|| {
        com(|s| {
            let app = s.janela.global::<App>();
            let t = if app.get_ver_original() && !app.get_original().is_empty() { app.get_original() } else { app.get_texto() };
            s.copiar(&t);
        });
    });
    app.on_copiar_tudo(|| {
        com(|s| {
            let t: Vec<&str> = s.itens.iter().filter(|i| i.situacao == Situacao::Pronto).map(|i| i.texto.as_str()).collect();
            let t = t.join("\n\n");
            s.copiar(&t);
        });
    });
    app.on_remover(|id| {
        com(|s| s.remover(id as i64));
    });
    app.on_limpar_prontos(|| {
        com(|s| {
            s.itens.retain(|i| matches!(i.situacao, Situacao::Esperando | Situacao::Processando));
            s.refazer_lista();
            s.mostrar_painel();
        });
    });
    app.on_abrir_fila(|id| {
        com(|s| {
            s.seguir = s.itens.iter().any(|i| i.id == id as i64 && i.situacao == Situacao::Processando);
            s.selecionar(id as i64);
        });
    });
    app.on_abrir_historico(|id| {
        com(|s| {
            s.janela.global::<App>().set_hist_sel(id);
            s.mostrar_painel();
        });
    });
    app.on_trocou_aba(|| {
        com(|s| s.mostrar_painel());
    });
    app.on_buscar(|b| {
        com(|s| s.buscar(&b));
    });
    app.on_apagar_historico(|id| {
        com(|s| s.apagar_registro(id as i64));
    });
    app.on_apagar_aberto(|| {
        com(|s| {
            let app = s.janela.global::<App>();
            if app.get_aba() == 1 {
                s.apagar_registro(app.get_hist_sel() as i64);
            } else {
                let id = app.get_fila_sel() as i64;
                let registro = s.itens.iter().find(|i| i.id == id).map_or(0, |i| i.registro);
                s.apagar_registro(registro);
                s.remover(id);
            }
        });
    });
    app.on_apagar_tudo(|| {
        com(|s| {
            let ok = s.historico.as_ref().is_some_and(|h| h.apagar_tudo().is_ok());
            for i in &mut s.itens {
                i.registro = 0;
            }
            s.buscar("");
            s.avisar(if ok { "Histórico apagado" } else { "Não foi possível apagar o histórico" });
        });
    });
    app.on_refazer(|| {
        com(|s| {
            let app = s.janela.global::<App>();
            let (id, i) = (app.get_fila_sel() as i64, app.get_idioma_escolhido().max(0) as usize);
            let codigo = idioma::ESCOLHAS.get(i).copied().unwrap_or("auto");
            let Some(item) = s.itens.iter_mut().find(|x| x.id == id) else { return };
            let registro = std::mem::take(&mut item.registro);
            item.situacao = Situacao::Esperando;
            item.detalhe = "Na fila".into();
            item.andamento = "Na fila".into();
            (item.falha, item.texto, item.original, item.info) = Default::default();
            item.progresso = 0.0;
            let p = Pedido { id, fonte: Fonte::Arquivo(item.arquivo.clone()), idioma: codigo.into() };
            // O texto novo substitui o antigo no historico.
            s.apagar_registro(registro);
            s.fila.adicionar(p);
            s.refletir(id);
        });
    });
    app.on_baixar(|| {
        com(|s| {
            let com_traducao = s.janela.global::<App>().get_com_traducao();
            s.baixar(if com_traducao { vec![Grupo::Rapido, Grupo::Traducao] } else { vec![Grupo::Rapido] });
        });
    });
    app.on_baixar_preciso(|| {
        com(|s| s.baixar(vec![Grupo::Preciso]));
    });
    app.on_parar_download(|| {
        com(|s| s.parar_download.store(true, Ordering::Relaxed));
    });
    app.on_mudou(|| {
        com(|s| s.ajustes_mudaram());
    });
    app.on_mudou_inicio(|ligar| {
        com(|s| {
            if !sistema::iniciar_com_windows(ligar) {
                s.janela.global::<App>().set_com_windows(!ligar);
                s.avisar("O Windows não permitiu mudar esta opção");
            }
        });
    });

    bandeja.on_abrir(mostrar_janela);
    bandeja.on_colar(|| {
        mostrar_janela();
        colar();
    });
    bandeja.on_sair(|| {
        let _ = slint::quit_event_loop();
    });

    janela.window().on_close_requested(|| {
        com(|s| {
            s.guardar_tamanho();
            if !s.config.avisou_bandeja {
                s.config.avisou_bandeja = true;
                s.config.gravar(&config::pasta_dados());
            }
        });
        CloseRequestResponse::HideWindow
    });
    janela.window().on_winit_window_event(|_, ev| {
        use winit::event::WindowEvent as W;
        match ev {
            W::HoveredFile(_) => {
                com(|s| s.janela.global::<App>().set_arrastando(true));
            }
            W::ThemeChanged(_) => {
                com(|s| s.janela.global::<Visual>().set_escuro(s.config.tema == 2 || (s.config.tema == 0 && sistema::tema_escuro())));
            }
            W::HoveredFileCancelled => {
                com(|s| s.janela.global::<App>().set_arrastando(false));
            }
            W::DroppedFile(p) => {
                let p = p.clone();
                com(|s| {
                    s.janela.global::<App>().set_arrastando(false);
                    s.chegaram(vec![p], 120);
                });
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

fn colar() {
    let v = sistema::arquivos_colados();
    com(|s| {
        if v.is_empty() {
            s.avisar("Copie um arquivo de áudio antes de colar");
        } else {
            s.chegaram(v, 0);
        }
    });
}

fn mostrar_janela() {
    let Some((j, tema)) = com(|s| (s.janela.clone_strong(), s.config.tema)) else { return };
    let _ = j.show();
    j.window().set_minimized(false);
    pintar(&j, tema);
    j.window().with_winit_window(|w| w.focus_window());
}

/// Clique na notificacao: mostra a janela com o audio aberto.
fn abrir_item(id: i64) {
    mostrar_janela();
    com(|s| {
        if s.itens.iter().any(|i| i.id == id) {
            s.janela.global::<App>().set_aba(0);
            s.selecionar(id);
        }
    });
}

/// Aplica o tema ao conteudo e a barra de titulo. 0 = igual ao Windows, 1 = claro, 2 = escuro.
fn pintar(j: &Janela, tema: i32) {
    j.invoke_aplicar_tema(tema);
    j.global::<Visual>().set_escuro(tema == 2 || (tema == 0 && sistema::tema_escuro()));
    j.window().with_winit_window(|w| {
        w.set_theme(match tema {
            1 => Some(winit::window::Theme::Light),
            2 => Some(winit::window::Theme::Dark),
            _ => None,
        })
    });
}

/// Atalho global: abre a janela ou, se ela ja estiver na frente, esconde.
fn alternar_janela() {
    let Some(j) = com(|s| s.janela.clone_strong()) else { return };
    let na_frente = j.window().is_visible() && j.window().with_winit_window(|w| w.has_focus()).unwrap_or(false);
    if na_frente {
        let _ = j.hide();
    } else {
        mostrar_janela();
    }
}

impl Estado {
    /// Junta arquivos que chegam separados (arrastar varios, "Abrir com") e os poe na ordem do nome:
    /// nos audios do WhatsApp, e a ordem em que foram enviados.
    fn chegaram(&mut self, v: Vec<PathBuf>, espera_ms: u64) {
        if v.is_empty() {
            return;
        }
        self.chegando.extend(v);
        self.espera_chegada.start(slint::TimerMode::SingleShot, Duration::from_millis(espera_ms), || {
            com(|s| s.enfileirar());
        });
    }

    fn enfileirar(&mut self) {
        let mut v = Vec::new();
        for p in std::mem::take(&mut self.chegando) {
            if p.is_dir() {
                let e_audio = |p: &PathBuf| {
                    p.is_file()
                        && p.extension().is_some_and(|e| audio::EXTENSOES.contains(&e.to_string_lossy().to_lowercase().as_str()))
                };
                v.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path()).filter(e_audio));
            } else {
                v.push(p);
            }
        }
        if v.is_empty() {
            return self.avisar("Não há áudios nesta pasta");
        }
        v.sort_by_cached_key(|p| chave_natural(&p.file_name().unwrap_or_default().to_string_lossy()));
        v.dedup();
        let parado = !self.trabalhando();
        if parado {
            self.copiados.clear();
        }
        self.seguir = true;
        let (mut primeiro, mut repetido) = (None, false);
        for p in v {
            let marca = vigia::impressao(&p).ok();
            // Compartilhar pelo WhatsApp tambem grava o audio na pasta vigiada: usa o que a vigia ja pos na lista.
            let ja = self.visto(marca).filter(|id| self.itens.iter().any(|i| i.id == *id && i.sozinho));
            if let Some(i) = self.itens.iter_mut().find(|i| Some(i.id) == ja) {
                i.sozinho = false;
                repetido = true;
            }
            let id = ja.unwrap_or_else(|| self.incluir(p, marca, false));
            primeiro.get_or_insert(id);
        }
        self.refazer_lista();
        self.janela.global::<App>().set_aba(0);
        if let (true, Some(id)) = (parado || repetido, primeiro) {
            self.selecionar(id);
        }
    }

    /// Audio novo em uma pasta vigiada. Nao mexe no que o usuario esta vendo.
    fn chegou_sozinho(&mut self, p: PathBuf, marca: vigia::Impressao) {
        if !self.config.vigiar || !modelos::grupo_pronto(Grupo::Rapido) || self.visto(Some(marca)).is_some() {
            return;
        }
        if !self.trabalhando() {
            self.copiados.clear();
        }
        let id = self.incluir(p, Some(marca), true);
        self.refazer_lista();
        // A maioria fica pronta antes disso e gera um aviso so.
        Timer::single_shot(Duration::from_millis(1200), move || {
            com(|s| {
                if s.itens.iter().any(|i| i.id == id && matches!(i.situacao, Situacao::Esperando | Situacao::Processando)) {
                    s.notificar(id, "Transcrevendo o áudio…", None);
                }
            });
        });
    }

    fn visto(&mut self, marca: Option<vigia::Impressao>) -> Option<i64> {
        self.vistos.retain(|v| v.1.elapsed() < Duration::from_secs(120));
        self.vistos.iter().find(|v| Some(v.0) == marca).map(|v| v.2)
    }

    /// `texto`: sem ele, mostra o nome do arquivo.
    fn notificar(&self, id: i64, titulo: &str, texto: Option<&str>) {
        let Some(i) = self.itens.iter().find(|i| i.id == id && i.sozinho) else { return };
        notificacao::mostrar(id, titulo, texto.unwrap_or(&i.nome), |id| {
            let _ = slint::invoke_from_event_loop(move || abrir_item(id));
        });
    }

    fn incluir(&mut self, p: PathBuf, marca: Option<vigia::Impressao>, sozinho: bool) -> i64 {
        let pode = modelos::grupo_pronto(Grupo::Rapido);
        let id = self.proximo_id;
        self.proximo_id += 1;
        if let Some(m) = marca {
            self.vistos.push((m, Instant::now(), id));
        }
        let espera = if pode { "Na fila" } else { "Esperando o download" };
        self.itens.push(Item {
            id,
            nome: p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(),
            arquivo: p.clone(),
            situacao: Situacao::Esperando,
            detalhe: espera.into(),
            progresso: 0.0,
            andamento: espera.into(),
            falha: String::new(),
            texto: String::new(),
            original: String::new(),
            info: String::new(),
            registro: 0,
            sozinho,
        });
        if pode {
            self.fila.adicionar(Pedido { id, fonte: Fonte::Arquivo(p), idioma: "auto".into() });
        }
        id
    }

    fn trabalhando(&self) -> bool {
        self.itens.iter().any(|i| matches!(i.situacao, Situacao::Esperando | Situacao::Processando))
    }

    fn ditar(&mut self, pcm: Vec<f32>, alvo: isize) {
        let id = self.proximo_id;
        self.proximo_id += 1;
        self.ditados.push((id, alvo));
        // Portugues fixo: em falas curtas, a deteccao de idioma erra mais.
        self.fila.adicionar(Pedido { id, fonte: Fonte::Ditado(pcm), idioma: "pt".into() });
    }

    fn evento_ditado(&mut self, id: i64, alvo: isize, e: Evento) {
        match e {
            Evento::Pronto { mut r, .. } => {
                r.texto = ditado::em_uma_linha(&r.texto);
                self.registrar("Ditado".into(), &r);
                ditado::entregar(r.texto, alvo);
            }
            Evento::Falhou { mensagem, .. } if mensagem == fila::SEM_FALA => ditado::terminar("Nenhuma fala ouvida. Confira o microfone"),
            Evento::Falhou { mensagem, .. } => ditado::terminar(&mensagem),
            Evento::Cancelado { .. } => ditado::terminar(""),
            _ => return,
        }
        self.ditados.retain(|d| d.0 != id);
    }

    /// Grava no historico; o `id` fica 0 se nao der.
    fn registrar(&mut self, nome: String, r: &Resultado) -> Registro {
        let mut reg = Registro {
            id: 0,
            nome,
            data: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64),
            duracao_ms: r.duracao_ms,
            idioma: r.idioma.clone(),
            texto: r.texto.clone(),
            original: r.original.clone(),
            tempo_ms: r.tempo_ms,
        };
        reg.id = self.historico.as_ref().and_then(|h| h.inserir(&reg).ok()).unwrap_or(0);
        if reg.id == 0 {
            self.avisar("O texto não foi salvo no histórico");
        }
        if self.janela.global::<App>().get_aba() == 1 {
            let b = self.janela.global::<App>().get_busca();
            self.buscar(&b);
        }
        reg
    }

    fn evento(&mut self, e: Evento) {
        if let Some(&(id, alvo)) = self.ditados.iter().find(|d| Some(d.0) == e.id()) {
            return self.evento_ditado(id, alvo, e);
        }
        match e {
            Evento::Motor(t) => self.janela.global::<App>().set_motor(t.into()),
            Evento::Comecou { id } => {
                self.mudar(id, |i| {
                    i.situacao = Situacao::Processando;
                    i.detalhe = "Abrindo…".into();
                    i.andamento = "Abrindo…".into();
                });
                // Um audio que chegou sozinho nao toma o lugar do que o usuario esta lendo.
                let lendo = self.janela.window().is_visible() && self.janela.global::<App>().get_aberto();
                if self.seguir && !(lendo && self.itens.iter().any(|i| i.id == id && i.sozinho)) {
                    self.selecionar(id);
                }
            }
            Evento::Andamento { id, texto } => self.mudar(id, |i| {
                i.detalhe = texto.into();
                i.andamento = texto.into();
            }),
            Evento::Texto { id, texto, original, progresso } => self.mudar(id, |i| {
                i.progresso = progresso;
                if original {
                    i.original = texto.clone();
                }
                i.texto = texto;
            }),
            Evento::Cancelado { id } => {
                self.itens.retain(|i| i.id != id);
                self.refazer_lista();
                self.mostrar_painel();
            }
            Evento::Falhou { id, mensagem } => {
                self.notificar(id, "Não deu para transcrever o áudio", Some(&mensagem));
                self.mudar(id, |i| {
                    i.situacao = Situacao::Erro;
                    i.detalhe = mensagem.clone();
                    i.falha = mensagem;
                });
            }
            Evento::Pronto { id, r } => {
                let Some(nome) = self.itens.iter().find(|i| i.id == id).map(|i| i.nome.clone()) else { return };
                let reg = self.registrar(nome, &r);
                if self.config.copiar_sozinho {
                    self.copiados.push(r.texto.clone());
                    let t = self.copiados.join("\n\n");
                    self.copiar(&t);
                }
                self.notificar(id, &format!("Áudio transcrito · {}", duracao(r.duracao_ms)), Some(if r.texto.is_empty() { &r.nota } else { &r.texto }));
                self.mudar(id, |i| {
                    i.situacao = Situacao::Pronto;
                    i.progresso = 1.0;
                    i.detalhe = resumo(&reg);
                    i.info = detalhes(&reg);
                    i.falha = r.nota;
                    i.texto = r.texto;
                    i.original = r.original;
                    i.registro = reg.id;
                });
            }
        }
    }

    fn mudar(&mut self, id: i64, f: impl FnOnce(&mut Item)) {
        if let Some(i) = self.itens.iter_mut().find(|i| i.id == id) {
            f(i);
            self.refletir(id);
        }
    }

    /// Leva um item para a tela: a linha da lista e, se estiver aberto, o painel.
    fn refletir(&mut self, id: i64) {
        if let Some(n) = self.itens.iter().position(|i| i.id == id) {
            let linha = linha(&self.itens[n]);
            if self.lista.row_data(n).as_ref() != Some(&linha) {
                self.lista.set_row_data(n, linha);
            }
        }
        self.contar();
        let app = self.janela.global::<App>();
        if app.get_aba() == 0 && app.get_fila_sel() as i64 == id {
            self.mostrar_painel();
        }
    }

    fn refazer_lista(&mut self) {
        self.lista.set_vec(self.itens.iter().map(linha).collect::<Vec<_>>());
        self.contar();
    }

    fn contar(&self) {
        let app = self.janela.global::<App>();
        let n = self.itens.iter().filter(|i| matches!(i.situacao, Situacao::Esperando | Situacao::Processando)).count();
        app.set_na_fila(n as i32);
        app.set_tem_prontos(self.itens.iter().any(|i| i.situacao == Situacao::Pronto));
        self.bandeja.set_estado(match n {
            0 => "Transcritor".into(),
            1 => "Transcritor: 1 áudio na fila".into(),
            n => slint::format!("Transcritor: {n} áudios na fila"),
        });
    }

    fn selecionar(&mut self, id: i64) {
        let app = self.janela.global::<App>();
        if app.get_fila_sel() as i64 != id {
            app.set_ver_original(false);
            app.set_idioma_escolhido(0);
        }
        app.set_fila_sel(id as i32);
        self.mostrar_painel();
    }

    fn mostrar_painel(&mut self) {
        let app = self.janela.global::<App>();
        // So escreve o que mudou: trocar o texto por outro igual perderia a selecao do usuario.
        let por = |titulo: &str, info: &str, texto: &str, original: &str, falha: &str| {
            app.set_titulo(titulo.into());
            app.set_info(info.into());
            if app.get_texto() != texto {
                app.set_texto(texto.into());
            }
            if app.get_original() != original {
                app.set_original(original.into());
            }
            app.set_falha(falha.into());
            app.set_aberto(true);
        };
        match app.get_aba() {
            0 => {
                let id = app.get_fila_sel() as i64;
                let Some(i) = self.itens.iter().find(|i| i.id == id) else { return app.set_aberto(false) };
                let ocupado = matches!(i.situacao, Situacao::Esperando | Situacao::Processando);
                // Durante a traducao, o original ja pode ser consultado, mas so quando for diferente.
                let original = if i.original == i.texto { "" } else { &i.original };
                por(&i.nome, &i.info, &i.texto, original, &i.falha);
                app.set_ocupado(ocupado);
                app.set_andamento(i.andamento.as_str().into());
                app.set_progresso(i.progresso);
                app.set_pode_refazer(!ocupado);
            }
            1 => {
                let id = app.get_hist_sel() as i64;
                let Some(r) = self.registros.iter().find(|r| r.id == id) else { return app.set_aberto(false) };
                let original = if r.original == r.texto { "" } else { &r.original };
                por(&r.nome, &detalhes(r), &r.texto, original, "");
                app.set_ocupado(false);
                app.set_pode_refazer(false);
            }
            _ => {}
        }
    }

    fn remover(&mut self, id: i64) {
        let Some(n) = self.itens.iter().position(|i| i.id == id) else { return };
        match self.itens[n].situacao {
            Situacao::Processando => {
                self.itens[n].detalhe = "Cancelando…".into();
                self.fila.cancelar(id);
                self.refletir(id);
            }
            s => {
                if s == Situacao::Esperando {
                    self.fila.cancelar(id);
                }
                self.itens.remove(n);
                self.refazer_lista();
                self.mostrar_painel();
            }
        }
    }

    fn buscar(&mut self, b: &str) {
        self.registros = self.historico.as_ref().and_then(|h| h.listar(b, 500).ok()).unwrap_or_default();
        self.lista_hist.set_vec(
            self.registros
                .iter()
                .map(|r| ItemHistorico {
                    id: r.id as i32,
                    nome: r.nome.as_str().into(),
                    detalhe: format!("{} · {}", sistema::data_local(r.data), resumo(r)).into(),
                    trecho: r.texto.chars().take(120).map(|c| if c == '\n' { ' ' } else { c }).collect::<String>().into(),
                })
                .collect::<Vec<_>>(),
        );
        self.mostrar_painel();
    }

    fn apagar_registro(&mut self, id: i64) {
        if id <= 0 {
            return;
        }
        let ok = self.historico.as_ref().is_some_and(|h| h.apagar(id).is_ok());
        if !ok {
            return self.avisar("Não foi possível apagar");
        }
        for i in self.itens.iter_mut().filter(|i| i.registro == id) {
            i.registro = 0;
        }
        if self.janela.global::<App>().get_aba() == 1 {
            let b = self.janela.global::<App>().get_busca();
            self.buscar(&b);
        }
    }

    fn copiar(&mut self, t: &str) {
        let ok = sistema::copiar_texto(t);
        self.avisar(if ok { "Texto copiado" } else { "Não foi possível copiar. Tente de novo" });
    }

    fn avisar(&mut self, t: &str) {
        self.janela.global::<App>().set_aviso(t.into());
        self.espera_aviso.start(slint::TimerMode::SingleShot, Duration::from_millis(2600), || {
            com(|s| s.janela.global::<App>().set_aviso("".into()));
        });
    }

    fn atualizar_pacotes(&mut self) {
        let app = self.janela.global::<App>();
        app.set_precisa_baixar(!modelos::grupo_pronto(Grupo::Rapido));
        app.set_falta_traducao(!modelos::grupo_pronto(Grupo::Traducao));
        app.set_preciso_instalado(modelos::grupo_pronto(Grupo::Preciso));
        app.set_tamanho_voz(tamanho(modelos::bytes_faltando(&[Grupo::Rapido])).into());
        app.set_tamanho_traducao(tamanho(modelos::bytes_faltando(&[Grupo::Traducao])).into());
        app.set_tamanho_preciso(tamanho(modelos::bytes_faltando(&[Grupo::Preciso])).into());
    }

    fn baixar(&mut self, grupos: Vec<Grupo>) {
        let app = self.janela.global::<App>();
        if app.get_baixando() {
            return;
        }
        app.set_baixando(true);
        app.set_baixado(0.0);
        app.set_baixar_erro("".into());
        app.set_baixar_texto("Conectando…".into());
        self.parar_download.store(false, Ordering::Relaxed);
        let parar = self.parar_download.clone();
        std::thread::spawn(move || {
            // Um grupo por vez: a voz ja pode ser usada enquanto a traducao termina de baixar.
            let total = modelos::bytes_faltando(&grupos).max(1);
            let mut antes = 0;
            let mut r = Ok(());
            for g in grupos {
                let deste = modelos::bytes_faltando(&[g]);
                r = modelos::baixar(&[g], &parar, |feito, _, vel| {
                    let feito = antes + feito;
                    let mut t = format!("Baixando: {} de {}", tamanho(feito), tamanho(total));
                    if vel > 0 {
                        t += &format!(" · {}", falta((total - feito.min(total)) / vel));
                    }
                    na_interface(move |s| {
                        let app = s.janela.global::<App>();
                        app.set_baixado(feito as f32 / total as f32);
                        app.set_baixar_texto(t.into());
                    });
                });
                antes += deste;
                if r.is_err() {
                    break;
                }
                na_interface(|s| s.pacote_chegou());
            }
            na_interface(move |s| {
                let app = s.janela.global::<App>();
                app.set_baixando(false);
                if let Err(e) = r {
                    app.set_baixar_erro(e.mensagem().into());
                }
                s.atualizar_pacotes();
            });
        });
    }

    /// Modelo novo no disco: solta os audios que esperavam e recarrega o que for preciso.
    fn pacote_chegou(&mut self) {
        self.atualizar_pacotes();
        self.fila.configurar(self.config.clone());
        if !modelos::grupo_pronto(Grupo::Rapido) {
            return;
        }
        for i in self.itens.iter_mut().filter(|i| i.andamento == "Esperando o download") {
            i.detalhe = "Na fila".into();
            i.andamento = "Na fila".into();
            self.fila.adicionar(Pedido { id: i.id, fonte: Fonte::Arquivo(i.arquivo.clone()), idioma: "auto".into() });
        }
        self.refazer_lista();
        self.mostrar_painel();
    }

    fn ajustes_mudaram(&mut self) {
        let app = self.janela.global::<App>();
        let antes = self.config.clone();
        self.config.modo = if app.get_preciso() { Modo::Preciso } else { Modo::Rapido };
        self.config.manter_carregado = app.get_manter();
        self.config.copiar_sozinho = app.get_copiar_sozinho();
        self.config.vigiar = app.get_vigiar();
        self.config.usar_gpu = app.get_usar_gpu();
        self.config.tema = app.get_tema();
        self.config.atalho = app.get_atalho();
        self.config.ditado = app.get_ditado();
        if self.config == antes {
            return;
        }
        if self.config.tema != antes.tema {
            pintar(&self.janela, self.config.tema);
        }
        if self.config.atalho != antes.atalho {
            let ok = sistema::definir_atalho(self.config.atalho);
            app.set_atalho_erro(if ok { "" } else { ATALHO_OCUPADO }.into());
        }
        if self.config.ditado != antes.ditado {
            let ok = sistema::definir_ditado(self.config.ditado);
            app.set_ditado_erro(if ok { "" } else { ATALHO_OCUPADO }.into());
        }
        self.config.gravar(&config::pasta_dados());
        self.fila.configurar(self.config.clone());
    }

    fn guardar_tamanho(&mut self) {
        let w = self.janela.window();
        if w.is_maximized() || w.is_minimized() {
            return;
        }
        let t = w.size().to_logical(w.scale_factor());
        if t.width >= 700.0 && (t.width, t.height) != (self.config.largura, self.config.altura) {
            (self.config.largura, self.config.altura) = (t.width, t.height);
            self.config.gravar(&config::pasta_dados());
        }
    }
}

fn linha(i: &Item) -> ItemFila {
    ItemFila {
        id: i.id as i32,
        nome: i.nome.as_str().into(),
        detalhe: i.detalhe.as_str().into(),
        situacao: i.situacao,
        progresso: i.progresso,
    }
}

/// `1:02 · Espanhol`
fn resumo(r: &Registro) -> String {
    format!("{} · {}", duracao(r.duracao_ms), idioma::nome(&r.idioma))
}

fn detalhes(r: &Registro) -> String {
    let traduzido = if !r.original.is_empty() && r.original != r.texto { ", traduzido para o português" } else { "" };
    format!(
        "{} · {}{traduzido} · feito em {} · {}",
        duracao(r.duracao_ms),
        idioma::nome(&r.idioma),
        segundos(r.tempo_ms),
        sistema::data_local(r.data)
    )
}

fn duracao(ms: i64) -> String {
    let s = (ms + 500) / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn segundos(ms: i64) -> String {
    match ms {
        0..=59_999 => format!("{:.1} s", ms as f64 / 1000.0).replace('.', ","),
        _ => format!("{} min {} s", ms / 60_000, ms / 1000 % 60),
    }
}

fn tamanho(b: u64) -> String {
    match b {
        0..=999_999_999 => format!("{} MB", b.div_ceil(1_000_000)),
        _ => format!("{:.1} GB", b as f64 / 1e9).replace('.', ","),
    }
}

fn falta(s: u64) -> String {
    match s {
        0..=59 => "falta menos de 1 minuto".into(),
        60..=119 => "falta cerca de 1 minuto".into(),
        _ => format!("faltam cerca de {} minutos", s / 60),
    }
}

/// Chave para ordenar nomes como o Explorador: `audio 2` vem antes de `audio 10`.
fn chave_natural(s: &str) -> Vec<(u64, String)> {
    let mut v = Vec::new();
    let mut resto = s.to_lowercase();
    while !resto.is_empty() {
        let n = resto.find(|c: char| c.is_ascii_digit()).unwrap_or(resto.len());
        let texto = resto[..n].to_string();
        resto.drain(..n);
        let d = resto.find(|c: char| !c.is_ascii_digit()).unwrap_or(resto.len());
        let numero = resto[..d].parse().unwrap_or(u64::MAX);
        resto.drain(..d);
        // Texto primeiro na comparacao; o numero que o segue desempata.
        v.push((0, texto));
        v.push((if d > 0 { numero } else { 0 }, String::new()));
    }
    v
}

/// Com TRANSCRITOR_MEDIR_ABERTURA=arquivo, grava os milissegundos entre a criacao do processo e a
/// primeira tela pronta. Usado nos testes de desempenho.
fn medir_abertura() {
    let Some(arq) = std::env::var_os("TRANSCRITOR_MEDIR_ABERTURA") else { return };
    // Executa quando a fila de eventos esvazia, depois do primeiro desenho.
    Timer::single_shot(Duration::ZERO, move || {
        Timer::single_shot(Duration::ZERO, move || {
            use windows::Win32::Foundation::FILETIME;
            use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
            use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
            let mut t = [FILETIME::default(); 4];
            let [a, b, c, d] = &mut t;
            // SAFETY: estruturas locais validas.
            let agora = unsafe {
                let _ = GetProcessTimes(GetCurrentProcess(), a, b, c, d);
                GetSystemTimePreciseAsFileTime()
            };
            let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
            let _ = std::fs::write(arq, format!("{}", (n(&agora) - n(&t[0])) / 10_000));
        });
    });
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn ordem_dos_audios_do_whatsapp() {
        let mut v = vec![
            "PTT-20261224-WA0010.opus",
            "PTT-20261224-WA0009.opus",
            "PTT-20261223-WA0100.opus",
            "WhatsApp Ptt 2026-12-24 at 10.05.09.ogg",
            "WhatsApp Ptt 2026-12-24 at 9.59.10.ogg",
            "audio 10.ogg",
            "audio 2.ogg",
        ];
        v.sort_by_cached_key(|s| chave_natural(s));
        assert_eq!(
            v,
            [
                "audio 2.ogg",
                "audio 10.ogg",
                "PTT-20261223-WA0100.opus",
                "PTT-20261224-WA0009.opus",
                "PTT-20261224-WA0010.opus",
                "WhatsApp Ptt 2026-12-24 at 9.59.10.ogg",
                "WhatsApp Ptt 2026-12-24 at 10.05.09.ogg",
            ]
        );
    }

    #[test]
    fn textos_de_tempo_e_tamanho() {
        assert_eq!(duracao(61_600), "1:02");
        assert_eq!(duracao(3_661_000), "1:01:01");
        assert_eq!(segundos(1_340), "1,3 s");
        assert_eq!(tamanho(334_728_224), "335 MB");
        assert_eq!(tamanho(1_205_491_584), "1,2 GB");
    }
}
