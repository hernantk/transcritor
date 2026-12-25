//! Notificacoes do Windows para os audios que chegam sozinhos (ver vigia.rs).

use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};
use windows::core::{w, IInspectable, Result, HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Registry::*;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager, ToastNotifier};

/// Um programa comum so consegue notificar com esta identidade no registro. O desinstalador apaga a chave.
const IDENTIDADE: &str = "Transcritor.App";
const CHAVE: PCWSTR = w!("Software\\Classes\\AppUserModelId\\Transcritor.App");

struct Pedido {
    id: i64,
    titulo: String,
    texto: String,
}

static ENVIO: OnceLock<Sender<Pedido>> = OnceLock::new();

/// Mostra a notificacao do audio `id`, no lugar da anterior dele. `clicou` roda em outra thread.
pub fn mostrar(id: i64, titulo: &str, texto: &str, clicou: fn(i64)) {
    let tx = ENVIO.get_or_init(|| {
        let (tx, rx) = channel::<Pedido>();
        // Falar com o Windows pode demorar: fica fora da thread da interface.
        std::thread::spawn(move || {
            // SAFETY: primeira chamada desta thread.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let sessao = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let Ok(n) = preparar() else { return };
            // Guardadas para o clique continuar valendo na central de notificacoes.
            let mut vivas: Vec<ToastNotification> = Vec::new();
            for p in rx {
                if let Ok(t) = enviar(&n, &p, sessao, clicou) {
                    vivas.push(t);
                    if vivas.len() > 50 {
                        vivas.remove(0);
                    }
                }
            }
        });
        tx
    });
    let _ = tx.send(Pedido { id, titulo: titulo.into(), texto: texto.into() });
}

/// As notificacoes deixam de responder ao clique quando o programa fecha: tira todas da central.
pub fn limpar() {
    if ENVIO.get().is_some() {
        let _ = ToastNotificationManager::History().and_then(|h| h.ClearWithId(&IDENTIDADE.into()));
    }
}

fn preparar() -> Result<ToastNotifier> {
    let icone = crate::config::pasta_programa().join("compartilhar").join("logo150.png");
    for (nome, valor) in [(w!("DisplayName"), "Transcritor".to_string()), (w!("IconUri"), icone.display().to_string())] {
        let v = HSTRING::from(valor);
        // SAFETY: grava um texto terminado em zero no registro do usuario atual.
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, CHAVE, nome, REG_SZ.0, Some(v.as_ptr() as *const _), (v.len() as u32 + 1) * 2).ok()? };
    }
    ToastNotificationManager::CreateToastNotifierWithId(&IDENTIDADE.into())
}

fn enviar(n: &ToastNotifier, p: &Pedido, sessao: u64, clicou: fn(i64)) -> Result<ToastNotification> {
    let xml = XmlDocument::new()?;
    xml.LoadXml(&montar(&p.titulo, &p.texto).into())?;
    let t = ToastNotification::CreateToastNotification(&xml)?;
    t.SetTag(&format!("{sessao}-{}", p.id).into())?;
    let id = p.id;
    t.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        clicou(id);
        Ok(())
    }))?;
    n.Show(&t)?;
    Ok(t)
}

fn montar(titulo: &str, texto: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual><audio silent=\"true\"/></toast>",
        escapar(titulo, 100),
        escapar(texto, 300)
    )
}

/// Corta no limite e troca o que o XML nao aceita. O Windows mostra poucas linhas; o texto inteiro fica no programa.
fn escapar(t: &str, limite: usize) -> String {
    let mut s = String::new();
    for (n, c) in t.trim().chars().enumerate() {
        if n == limite {
            s.push('…');
            break;
        }
        match c {
            '&' => s += "&amp;",
            '<' => s += "&lt;",
            '>' => s += "&gt;",
            '"' => s += "&quot;",
            c if c.is_control() => s.push(' '),
            c => s.push(c),
        }
    }
    s
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn xml_valido_com_qualquer_texto() {
        let x = montar("Áudio & <teste>", &("fala \"solta\"\n\u{1}😀 ".to_string() + &"a".repeat(400)));
        assert!(x.contains("Áudio &amp; &lt;teste&gt;") && x.contains("a…</text>") && !x.contains('\u{1}'));
        XmlDocument::new().unwrap().LoadXml(&x.into()).unwrap();
    }
}
