//! Captura do microfone padrao pelo WASAPI, ja em 16 kHz mono. O aparelho so fica aberto durante a gravacao.

use crate::audio::HZ;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

/// Continua ouvindo um pouco depois de soltar a tecla, para nao cortar a ultima silaba.
pub const SOBRA_MS: u64 = 150;
/// Limite de seguranca: 5 minutos.
const MAX_AMOSTRAS: usize = 5 * 60 * HZ as usize;
const FORMATO_FLOAT: u16 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErroMicrofone {
    Ausente,
    Bloqueado,
    Falhou,
}

impl ErroMicrofone {
    pub fn mensagem(self) -> &'static str {
        match self {
            Self::Ausente => "Nenhum microfone encontrado",
            Self::Bloqueado => "Microfone bloqueado. Libere em Configurações do Windows > Privacidade > Microfone",
            Self::Falhou => "Não foi possível usar o microfone. Outro programa pode estar com ele",
        }
    }
}

impl From<windows::core::Error> for ErroMicrofone {
    fn from(e: windows::core::Error) -> Self {
        if e.code() == E_ACCESSDENIED {
            Self::Bloqueado
        } else {
            Self::Falhou
        }
    }
}

/// Grava enquanto `continuar` for verdadeiro. `comecou` e chamada quando o microfone ja esta ouvindo.
pub fn gravar(continuar: impl Fn() -> bool, comecou: impl FnOnce()) -> Result<Vec<f32>, ErroMicrofone> {
    let formato = WAVEFORMATEX {
        wFormatTag: FORMATO_FLOAT,
        nChannels: 1,
        nSamplesPerSec: HZ,
        nAvgBytesPerSec: HZ * 4,
        nBlockAlign: 4,
        wBitsPerSample: 32,
        cbSize: 0,
    };
    // SAFETY: chamadas COM padrao, todas nesta thread; `formato` vive durante a chamada.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let lista: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let aparelho = lista.GetDefaultAudioEndpoint(eCapture, eConsole).map_err(|_| ErroMicrofone::Ausente)?;
        let cliente: IAudioClient = aparelho.Activate(CLSCTX_ALL, None)?;
        // O proprio Windows converte a taxa e os canais do aparelho.
        let opcoes = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        // 1 s de folga (em unidades de 100 ns): uma demora desta thread nao perde audio.
        cliente.Initialize(AUDCLNT_SHAREMODE_SHARED, opcoes, 10_000_000, 0, &formato, None)?;
        let leitor: IAudioCaptureClient = cliente.GetService()?;
        cliente.Start()?;
        comecou();

        let mut pcm = Vec::new();
        let mut soltou: Option<Instant> = None;
        loop {
            match esvaziar(&leitor, &mut pcm) {
                // Microfone desconectado no meio: aproveita o que ja foi dito.
                Err(e) if pcm.is_empty() => return Err(e.into()),
                Err(_) => break,
                Ok(()) => {}
            }
            if soltou.is_none() && (!continuar() || pcm.len() >= MAX_AMOSTRAS) {
                soltou = Some(Instant::now());
            }
            if soltou.is_some_and(|t| t.elapsed() >= Duration::from_millis(SOBRA_MS)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = cliente.Stop();
        Ok(pcm)
    }
}

/// SAFETY: `leitor` precisa vir de um cliente iniciado em float de 32 bits mono.
unsafe fn esvaziar(leitor: &IAudioCaptureClient, pcm: &mut Vec<f32>) -> windows::core::Result<()> {
    while leitor.GetNextPacketSize()? > 0 {
        let (mut p, mut n, mut marcas) = (std::ptr::null_mut(), 0u32, 0u32);
        leitor.GetBuffer(&mut p, &mut n, &mut marcas, None, None)?;
        if marcas & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null() {
            pcm.resize(pcm.len() + n as usize, 0.0);
        } else {
            pcm.extend_from_slice(std::slice::from_raw_parts(p as *const f32, n as usize));
        }
        leitor.ReleaseBuffer(n)?;
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Usa o microfone de verdade por 1 segundo; o som e descartado. Rodar com `-- --ignored`.
    #[test]
    #[ignore]
    fn grava_um_segundo() {
        let t0 = Instant::now();
        let inicio = std::cell::Cell::new(None);
        let ouvindo = || inicio.get().is_none_or(|t: Instant| t.elapsed() < Duration::from_secs(1));
        let pcm = gravar(ouvindo, || inicio.set(Some(Instant::now()))).unwrap();
        let s = pcm.len() as f32 / HZ as f32;
        println!("abriu em {} ms; {s:.2} s gravados", (inicio.get().unwrap() - t0).as_millis());
        assert!((0.9..1.4).contains(&s), "{s}");
        assert!(pcm.iter().all(|x| x.is_finite()));
    }
}
