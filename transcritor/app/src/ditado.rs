//! Ditado: grava o microfone enquanto a tecla esta pressionada e cola o texto no programa em uso.
//!
//! A tecla chega pelo atalho global do Windows e so ela e consultada depois: o programa nao ve o que e digitado.

use crate::audio::HZ;
use crate::modelos::{self, Grupo};
use crate::{balao, microfone, sistema};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::OnceLock;
use std::time::Duration;

/// Toque mais curto que isto nao tem fala.
const MINIMO_MS: u64 = 300;
/// Tempo para o outro programa ler a area de transferencia antes de ela voltar ao que era.
const ESPERA_COLAR: Duration = Duration::from_millis(500);

const ERRO_COLAR: &str = "Não foi possível colar. O texto está no histórico do Transcritor";

static GRAVANDO: AtomicBool = AtomicBool::new(false);

/// Comeca a gravar em outra thread. `pronto` recebe o som e a janela que estava em uso.
pub fn gravar(tecla: u32, pronto: fn(Vec<f32>, isize)) {
    if GRAVANDO.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        sessao(tecla, pronto);
        GRAVANDO.store(false, Ordering::SeqCst);
    });
}

fn sessao(tecla: u32, pronto: fn(Vec<f32>, isize)) {
    let alvo = sistema::janela_em_uso();
    if !modelos::grupo_pronto(Grupo::Rapido) {
        return balao::passageiro("Baixe os arquivos de voz no Transcritor antes de ditar");
    }
    // O Windows esconde deste programa o estado da tecla e recusa a colagem.
    if sistema::protegida(alvo) {
        return balao::passageiro("O ditado não funciona em programas abertos como administrador");
    }
    match microfone::gravar(|| sistema::pressionada(tecla), balao::ouvindo) {
        Ok(pcm) if pcm.len() as u64 * 1000 / (HZ as u64) < MINIMO_MS + microfone::SOBRA_MS => {
            balao::passageiro("Segure a tecla enquanto fala")
        }
        Ok(pcm) => {
            balao::fixo("Transcrevendo…");
            pronto(pcm, alvo);
        }
        Err(e) => balao::passageiro(e.mensagem()),
    }
}

/// Mostra como o ditado acabou; vazio so esconde o balao. Se outro ja estiver sendo gravado, o balao e dele.
pub fn terminar(aviso: &str) {
    if GRAVANDO.load(Ordering::SeqCst) {
        return;
    }
    if aviso.is_empty() {
        balao::esconder();
    } else {
        balao::passageiro(aviso);
    }
}

/// Cola o texto na janela `alvo`, se ela ainda estiver em uso; senao, deixa copiado. Um texto por vez, em ordem.
pub fn entregar(texto: String, alvo: isize) {
    static ENVIO: OnceLock<Sender<(String, isize)>> = OnceLock::new();
    let tx = ENVIO.get_or_init(|| {
        let (tx, rx) = channel::<(String, isize)>();
        std::thread::spawn(move || rx.iter().for_each(|(t, a)| colar(&t, a)));
        tx
    });
    let _ = tx.send((texto, alvo));
}

fn colar(texto: &str, alvo: isize) {
    let em_uso = || sistema::janela_em_uso() == alvo;
    // Com Ctrl, Shift, Alt ou Win ainda pressionados, o Ctrl+V viraria outro comando.
    if !em_uso() || sistema::e_deste_programa(alvo) || !sistema::esperar_modificadores(Duration::from_secs(3)) || !em_uso() {
        return terminar(if sistema::copiar_texto(texto) { "Texto copiado. Cole com Ctrl + V" } else { ERRO_COLAR });
    }
    let antes = sistema::guardar_area();
    if !sistema::copiar_passageiro(texto) {
        if let Some(a) = antes {
            sistema::devolver_area(&a);
        }
        return terminar(ERRO_COLAR);
    }
    let marca = sistema::marca_da_area();
    sistema::ctrl_v();
    terminar("");
    std::thread::sleep(ESPERA_COLAR);
    // Se alguem copiou outra coisa nesse meio tempo, vale a copia nova.
    if let Some(a) = antes.filter(|_| sistema::marca_da_area() == marca) {
        sistema::devolver_area(&a);
    }
}

/// O reconhecedor separa pausas longas em paragrafos. No ditado, uma quebra de linha poderia enviar uma mensagem
/// ou executar um comando.
pub fn em_uma_linha(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod testes {
    #[test]
    fn sem_quebras_de_linha() {
        assert_eq!(super::em_uma_linha(" Primeiro.\n\nSegundo.\r\n"), "Primeiro. Segundo.");
    }
}
