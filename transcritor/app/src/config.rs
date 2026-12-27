//! Pastas do aplicativo e preferencias do usuario.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Pasta dos dados: historico, preferencias e modelos baixados.
pub fn pasta_dados() -> PathBuf {
    let p = match std::env::var_os("TRANSCRITOR_DADOS") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_else(|| ".".into())).join("Transcritor"),
    };
    let _ = std::fs::create_dir_all(&p);
    p
}

/// Apaga as copias que o Compartilhar.exe deixa em `recebidos` depois de um dia. O texto continua no historico.
pub fn limpar_recebidos(dados: &Path) {
    let Ok(pastas) = std::fs::read_dir(dados.join("recebidos")) else { return };
    for p in pastas.flatten() {
        let velha = p.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if velha.is_some_and(|t| t.as_secs() > 24 * 3600) {
            let _ = std::fs::remove_dir_all(p.path());
        }
    }
}

pub fn pasta_programa() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_else(|| ".".into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Modo {
    #[default]
    Rapido,
    Preciso,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub modo: Modo,
    pub manter_carregado: bool,
    pub copiar_sozinho: bool,
    /// Transcrever os audios que o usuario baixar do WhatsApp (ver vigia.rs).
    pub vigiar: bool,
    pub usar_gpu: bool,
    /// 0 = igual ao Windows, 1 = claro, 2 = escuro.
    pub tema: i32,
    /// Indice em `sistema::ATALHOS`.
    pub atalho: i32,
    /// Indice em `sistema::TECLAS_DITADO`; 0 = desligado.
    pub ditado: i32,
    pub avisou_bandeja: bool,
    pub largura: f32,
    pub altura: f32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            modo: Modo::Rapido,
            manter_carregado: true,
            copiar_sozinho: false,
            vigiar: true,
            usar_gpu: true,
            tema: 0,
            atalho: 0,
            ditado: 0,
            avisou_bandeja: false,
            largura: 980.0,
            altura: 660.0,
        }
    }
}

impl Config {
    pub fn ler(pasta: &Path) -> Config {
        std::fs::read(pasta.join("preferencias.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Grava em arquivo temporario e troca, para nunca deixar o arquivo pela metade.
    pub fn gravar(&self, pasta: &Path) {
        let tmp = pasta.join("preferencias.tmp");
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            if std::fs::write(&tmp, b).is_ok() {
                let _ = std::fs::rename(tmp, pasta.join("preferencias.json"));
            }
        }
    }
}
