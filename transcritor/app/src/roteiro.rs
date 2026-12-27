//! Controle por linhas em stdin, so para testes automaticos (`--features teste`).
//!
//! foto ARQUIVO | clique X Y | mouse X Y | tecla TEXTO | ctrl LETRA | escreve TEXTO | solta ARQUIVO | atalho | fecha | abre ID | painel | dita JANELA ARQUIVO | balao TEXTO | sai

use super::*;
use slint::platform::{Key, PointerEventButton, WindowEvent as E};
use slint::LogicalPosition;
use std::io::{BufRead, Write};

pub fn iniciar() {
    std::thread::spawn(|| {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            let (tx, rx) = std::sync::mpsc::channel();
            let _ = slint::invoke_from_event_loop(move || {
                let _ = tx.send(executar(&l));
            });
            let r = rx.recv().unwrap_or_else(|_| "fim".into());
            println!("{r}");
            let _ = std::io::stdout().flush();
        }
    });
}

fn executar(l: &str) -> String {
    let (cmd, resto) = l.split_once(' ').unwrap_or((l, ""));
    let Some(j) = com(|s| s.janela.clone_strong()) else { return "erro".into() };
    let w = j.window();
    let ponto = || {
        let v: Vec<f32> = resto.split(' ').filter_map(|x| x.parse().ok()).collect();
        LogicalPosition::new(v[0], v[1])
    };
    let tecla = |t: SharedString| {
        w.dispatch_event(E::KeyPressed { text: t.clone() });
        w.dispatch_event(E::KeyReleased { text: t });
    };
    match cmd {
        "foto" => match w.take_snapshot() {
            Ok(b) => {
                let mut v = format!("P6 {} {} 255\n", b.width(), b.height()).into_bytes();
                b.as_slice().iter().for_each(|p| v.extend([p.r, p.g, p.b]));
                std::fs::write(resto, v).map_or_else(|e| e.to_string(), |_| "ok".into())
            }
            Err(e) => format!("erro {e}"),
        },
        "mouse" => {
            w.dispatch_event(E::PointerMoved { position: ponto() });
            "ok".into()
        }
        "clique" => {
            let (position, button) = (ponto(), PointerEventButton::Left);
            w.dispatch_event(E::PointerMoved { position });
            w.dispatch_event(E::PointerPressed { position, button });
            w.dispatch_event(E::PointerReleased { position, button });
            "ok".into()
        }
        "tecla" => {
            tecla(match resto {
                "tab" => Key::Tab.into(),
                "enter" => Key::Return.into(),
                "esc" => Key::Escape.into(),
                t => t.into(),
            });
            "ok".into()
        }
        "ctrl" => {
            w.dispatch_event(E::KeyPressed { text: Key::Control.into() });
            tecla(resto.into());
            w.dispatch_event(E::KeyReleased { text: Key::Control.into() });
            "ok".into()
        }
        "escreve" => {
            resto.chars().for_each(|c| tecla(c.into()));
            "ok".into()
        }
        "solta" => {
            com(|s| s.chegaram(vec![resto.into()], 120));
            "ok".into()
        }
        "atalho" => {
            alternar_janela();
            format!("visivel={}", w.is_visible())
        }
        "fecha" => {
            w.dispatch_event(E::CloseRequested);
            format!("visivel={}", w.is_visible())
        }
        "estado" => com(|s| {
            s.itens.iter().map(|i| format!("{}|{:?}|{}|{}|{}", i.nome, i.situacao, i.info, i.falha, i.texto.replace('\n', "/"))).collect::<Vec<_>>().join("\t")
        })
        .unwrap_or_default(),
        "abre" => {
            abrir_item(resto.parse().unwrap_or(0));
            "ok".into()
        }
        "painel" => {
            let app = j.global::<App>();
            format!("{}|visivel={}|{}", app.get_titulo(), w.is_visible(), app.get_texto())
        }
        // Como se o arquivo tivesse sido falado com a janela (numero do HWND) em uso.
        "dita" => {
            let (alvo, arquivo) = resto.split_once(' ').unwrap_or_default();
            let Ok(pcm) = audio::decodificar(std::path::Path::new(arquivo)) else { return "erro".into() };
            com(|s| s.ditar(pcm, alvo.parse().unwrap_or(0)));
            "ok".into()
        }
        "balao" => {
            match resto {
                "" => balao::esconder(),
                "ouvindo" => balao::ouvindo(),
                t => balao::passageiro(t),
            }
            "ok".into()
        }
        "sai" => {
            let _ = slint::quit_event_loop();
            "ok".into()
        }
        _ => "?".into(),
    }
}
