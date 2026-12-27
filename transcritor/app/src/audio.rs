//! Decodificacao de audio: qualquer formato aceito -> PCM 16 kHz mono f32.
//!
//! 1. Ogg/Opus (WhatsApp): leitor Ogg proprio + libopus, que ja entrega 16 kHz mono.
//! 2. MP3, M4A, AAC, WAV, FLAC, Ogg/Vorbis: Symphonia.
//! 3. O que sobrar (HE-AAC, AMR, WMA...): Media Foundation do Windows.

use std::fs::File;
use std::path::Path;

pub const HZ: u32 = 16_000;

/// Formatos oferecidos em "Abrir com" e aceitos ao arrastar uma pasta.
pub const EXTENSOES: &[&str] = &[
    "ogg", "opus", "oga", "mp3", "mpeg", "mpga", "m4a", "aac", "wav", "mp4", "flac", "amr", "3gp", "wma", "webm",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErroAudio {
    NaoEncontrado,
    SemAcesso,
    Vazio,
    Formato,
    Longo,
}

/// Limite de seguranca: 6 horas de audio ja ocupam 1,4 GB de memoria.
const MAX_AMOSTRAS: usize = 6 * 3600 * HZ as usize;

pub fn decodificar(caminho: &Path) -> Result<Vec<f32>, ErroAudio> {
    let dados = std::fs::metadata(caminho).map_err(erro_io)?;
    if !dados.is_file() {
        return Err(ErroAudio::Formato);
    }
    if dados.len() == 0 {
        return Err(ErroAudio::Vazio);
    }
    // Confere o acesso antes de tudo, para dar a mensagem certa.
    let mut inicio = [0u8; 64];
    {
        use std::io::Read;
        let mut f = File::open(caminho).map_err(erro_io)?;
        let _ = f.read(&mut inicio).map_err(erro_io)?;
    }

    let mut pcm = None;
    if &inicio[..4] == b"OggS" && inicio.windows(8).any(|w| w == b"OpusHead") {
        let bytes = std::fs::read(caminho).map_err(erro_io)?;
        pcm = Some(ogg_opus(&bytes)).filter(|p| !p.is_empty());
    }
    let pcm = match pcm {
        Some(p) => p,
        None => match symphonia(caminho) {
            Ok(p) if !p.is_empty() => p,
            Err(ErroAudio::Longo) => return Err(ErroAudio::Longo),
            _ => media_foundation(caminho).ok_or(ErroAudio::Formato)?,
        },
    };
    if pcm.is_empty() {
        return Err(ErroAudio::Vazio);
    }
    if pcm.len() > MAX_AMOSTRAS {
        return Err(ErroAudio::Longo);
    }
    Ok(normalizar(pcm))
}

fn erro_io(e: std::io::Error) -> ErroAudio {
    match e.kind() {
        std::io::ErrorKind::NotFound => ErroAudio::NaoEncontrado,
        _ => ErroAudio::SemAcesso,
    }
}

/// Remove valores invalidos e levanta gravacoes muito baixas, sem amplificar silencio.
pub fn normalizar(mut p: Vec<f32>) -> Vec<f32> {
    let mut pico = 0f32;
    for x in p.iter_mut() {
        if !x.is_finite() {
            *x = 0.0;
        }
        pico = pico.max(x.abs());
    }
    if pico > 1.0 || (pico > 0.004 && pico < 0.25) {
        let g = if pico > 1.0 { 1.0 / pico } else { 0.5 / pico };
        p.iter_mut().for_each(|x| *x *= g);
    }
    p
}

// ---------------------------------------------------------------------------------------------
// Ogg/Opus

/// Percorre as paginas Ogg e decodifica os pacotes do primeiro fluxo Opus. Paginas danificadas ou
/// cortadas (download incompleto) sao puladas: o que foi lido ate ali e aproveitado.
fn ogg_opus(b: &[u8]) -> Vec<f32> {
    let Ok(mut dec) = opus::Decoder::new(HZ, opus::Channels::Mono) else {
        return Vec::new();
    };
    let mut saida: Vec<f32> = Vec::new();
    let mut quadro = vec![0f32; (HZ as usize / 1000) * 120];
    let mut pacote: Vec<u8> = Vec::new();
    let mut serie: Option<u32> = None;
    let (mut n_pacote, mut pular) = (0u32, 0usize);
    let mut i = 0;
    while i + 27 <= b.len() {
        if &b[i..i + 4] != b"OggS" {
            i += 1;
            continue;
        }
        let tipo = b[i + 5];
        let s = u32::from_le_bytes([b[i + 14], b[i + 15], b[i + 16], b[i + 17]]);
        let n_seg = b[i + 26] as usize;
        let ini = i + 27 + n_seg;
        if ini > b.len() {
            break;
        }
        let laco = &b[i + 27..ini];
        let total: usize = laco.iter().map(|&x| x as usize).sum();
        let corpo = &b[ini..(ini + total).min(b.len())];
        i = ini + total;

        if serie.is_none() && corpo.starts_with(b"OpusHead") {
            serie = Some(s);
            if corpo.len() >= 12 {
                // O pre-skip vem em amostras de 48 kHz.
                pular = u16::from_le_bytes([corpo[10], corpo[11]]) as usize / 3;
            }
        }
        if serie != Some(s) {
            continue;
        }
        if tipo & 1 == 0 {
            pacote.clear();
        }
        let mut p = 0;
        for &t in laco {
            let fim = p + t as usize;
            if fim > corpo.len() {
                break;
            }
            pacote.extend_from_slice(&corpo[p..fim]);
            p = fim;
            if t < 255 {
                n_pacote += 1;
                // Os dois primeiros pacotes sao cabecalhos (OpusHead e OpusTags).
                if n_pacote > 2 && !pacote.is_empty() {
                    if let Ok(n) = dec.decode_float(&pacote, &mut quadro, false) {
                        saida.extend_from_slice(&quadro[..n]);
                    }
                }
                pacote.clear();
            }
        }
        if saida.len() > MAX_AMOSTRAS {
            break;
        }
    }
    saida.drain(..pular.min(saida.len()));
    saida
}

// ---------------------------------------------------------------------------------------------
// Symphonia

fn symphonia(caminho: &Path) -> Result<Vec<f32>, ErroAudio> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::errors::Error;
    use symphonia::core::formats::{probe::Hint, FormatOptions, TrackType};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    let f = File::open(caminho).map_err(erro_io)?;
    let mss = MediaSourceStream::new(Box::new(f), Default::default());
    let mut dica = Hint::new();
    if let Some(e) = caminho.extension().and_then(|e| e.to_str()) {
        dica.with_extension(e);
    }
    let ruim = |_| ErroAudio::Formato;
    let mut formato = symphonia::default::get_probe()
        .probe(&dica, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(ruim)?;
    let trilha = formato.default_track(TrackType::Audio).ok_or(ErroAudio::Formato)?;
    let id = trilha.id;
    let params = trilha
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or(ErroAudio::Formato)?;
    let mut dec = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(ruim)?;

    let mut conv: Option<Conversor> = None;
    let mut inter: Vec<f32> = Vec::new();
    let mut saida = Vec::new();
    let mut erros = 0;
    // Fim inesperado do arquivo encerra a leitura sem descartar o que ja foi decodificado.
    while let Ok(Some(p)) = formato.next_packet() {
        if p.track_id != id {
            continue;
        }
        match dec.decode(&p) {
            Ok(buf) => {
                let (hz, canais) = (buf.spec().rate(), buf.spec().channels().count());
                buf.copy_to_vec_interleaved(&mut inter);
                conv.get_or_insert_with(|| Conversor::novo(hz)).empurrar(&inter, canais, &mut saida);
                if saida.len() > MAX_AMOSTRAS {
                    return Err(ErroAudio::Longo);
                }
            }
            Err(Error::DecodeError(_)) | Err(Error::IoError(_)) => {
                erros += 1;
                if erros > 50 && saida.is_empty() {
                    return Err(ErroAudio::Formato);
                }
            }
            Err(_) => break,
        }
    }
    if let Some(c) = conv {
        c.terminar(&mut saida);
    }
    Ok(saida)
}

// ---------------------------------------------------------------------------------------------
// Media Foundation

fn media_foundation(caminho: &Path) -> Option<Vec<f32>> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::core::w;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

    // As edicoes "N" do Windows vem sem estas bibliotecas. build.rs deixa a carga para o primeiro uso;
    // chamar uma funcao sem a biblioteca existir derrubaria o programa.
    for dll in [w!("mfplat.dll"), w!("mfreadwrite.dll")] {
        // SAFETY: so carrega bibliotecas da pasta do sistema.
        unsafe { LoadLibraryExW(dll, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()?;
    }
    let w: Vec<u16> = caminho.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: chamadas COM padrao; todos os ponteiros sao validos durante a chamada.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE).ok()?;
        let r = (|| -> windows::core::Result<Vec<f32>> {
            let leitor = MFCreateSourceReaderFromURL(PCWSTR(w.as_ptr()), None)?;
            let audio = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
            leitor.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            leitor.SetStreamSelection(audio, true)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            leitor.SetCurrentMediaType(audio, None, &t)?;
            let real = leitor.GetCurrentMediaType(audio)?;
            let hz = real.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            let canais = real.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?.max(1) as usize;
            let mut conv = Conversor::novo(hz);
            let mut saida = Vec::new();
            loop {
                let (mut marcas, mut amostra) = (0u32, None);
                leitor.ReadSample(audio, 0, None, Some(&mut marcas), None, Some(&mut amostra))?;
                if let Some(a) = amostra {
                    let buf = a.ConvertToContiguousBuffer()?;
                    let (mut p, mut n) = (std::ptr::null_mut(), 0u32);
                    buf.Lock(&mut p, None, Some(&mut n))?;
                    let fatia: Vec<f32> = std::slice::from_raw_parts(p, n as usize)
                        .chunks_exact(4)
                        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                        .collect();
                    buf.Unlock()?;
                    conv.empurrar(&fatia, canais, &mut saida);
                }
                if marcas & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 || saida.len() > MAX_AMOSTRAS {
                    break;
                }
            }
            conv.terminar(&mut saida);
            Ok(saida)
        })();
        let _ = MFShutdown();
        r.ok()
    }
}

// ---------------------------------------------------------------------------------------------
// Conversao de taxa

/// Mistura os canais e converte para 16 kHz com filtro sinc janelado (Hann), corte em 7,6 kHz.
struct Conversor {
    passo: f64,
    meia: usize,
    tabela: Vec<f32>,
    fases: usize,
    hist: Vec<f32>,
    /// Posicao da proxima amostra de saida, em amostras de entrada, relativa a `hist[0]`.
    pos: f64,
    direto: bool,
}

impl Conversor {
    fn novo(hz: u32) -> Self {
        let hz = hz.max(1);
        let passo = hz as f64 / HZ as f64;
        let corte = (0.95 / passo).min(0.95); // fracao de Nyquist da entrada
        let meia = (16.0 * passo.max(1.0)).ceil() as usize;
        let fases = 256;
        let largura = 2 * meia;
        let mut tabela = vec![0f32; (fases + 1) * largura];
        for f in 0..=fases {
            let frac = f as f64 / fases as f64;
            let linha = &mut tabela[f * largura..(f + 1) * largura];
            let mut soma = 0.0;
            for (k, v) in linha.iter_mut().enumerate() {
                let x = k as f64 - (meia as f64 - 1.0) - frac;
                let a = std::f64::consts::PI * x * corte;
                let sinc = if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                let j = 0.5 + 0.5 * (std::f64::consts::PI * x / meia as f64).clamp(-std::f64::consts::PI, std::f64::consts::PI).cos();
                *v = (sinc * j) as f32;
                soma += sinc * j;
            }
            linha.iter_mut().for_each(|v| *v /= soma as f32);
        }
        // Silencio inicial, para que a primeira amostra tenha vizinhos dos dois lados.
        Conversor { passo, meia, tabela, fases, hist: vec![0.0; meia], pos: meia as f64, direto: hz == HZ }
    }

    fn empurrar(&mut self, inter: &[f32], canais: usize, saida: &mut Vec<f32>) {
        let c = canais.max(1);
        let mono = inter.chunks_exact(c).map(|q| q.iter().sum::<f32>() / c as f32);
        if self.direto {
            saida.extend(mono);
            return;
        }
        self.hist.extend(mono);
        self.gerar(saida);
    }

    fn gerar(&mut self, saida: &mut Vec<f32>) {
        let largura = 2 * self.meia;
        loop {
            let base = self.pos.floor() as usize;
            if base + self.meia >= self.hist.len() {
                break;
            }
            let fase = ((self.pos - base as f64) * self.fases as f64).round() as usize;
            let linha = &self.tabela[fase * largura..(fase + 1) * largura];
            let ini = base + 1 - self.meia;
            let jan = &self.hist[ini..ini + largura];
            saida.push(linha.iter().zip(jan).map(|(a, b)| a * b).sum());
            self.pos += self.passo;
        }
        let usado = (self.pos.floor() as usize).saturating_sub(self.meia);
        if usado > 65_536 {
            self.hist.drain(..usado);
            self.pos -= usado as f64;
        }
    }

    fn terminar(mut self, saida: &mut Vec<f32>) {
        if !self.direto {
            self.hist.extend(std::iter::repeat_n(0.0, self.meia));
            self.gerar(saida);
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn seno(hz: u32, f: f32, s: f32) -> Vec<f32> {
        (0..(hz as f32 * s) as usize).map(|i| (i as f32 * f * std::f32::consts::TAU / hz as f32).sin() * 0.5).collect()
    }
    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn converte_taxa_preservando_voz_e_cortando_agudos() {
        for hz in [8_000, 22_050, 44_100, 48_000] {
            let mut s = Vec::new();
            let mut c = Conversor::novo(hz);
            // Em pedacos irregulares, como chegam do decodificador.
            for p in seno(hz, 1000.0, 1.0).chunks(777) {
                c.empurrar(p, 1, &mut s);
            }
            c.terminar(&mut s);
            assert!((s.len() as i64 - 16_000).abs() < 40, "{hz}: {}", s.len());
            let r = rms(&s[2000..14_000]);
            assert!((r - 0.3535).abs() < 0.01, "{hz}: rms {r}");
        }
        let mut s = Vec::new();
        let mut c = Conversor::novo(48_000);
        c.empurrar(&seno(48_000, 11_000.0, 1.0), 1, &mut s);
        assert!(rms(&s[1000..15_000]) < 0.01, "agudo acima de 8 kHz deveria sumir");
    }

    #[test]
    fn mistura_estereo() {
        let mut s = Vec::new();
        Conversor::novo(HZ).empurrar(&[1.0, 0.0, 0.5, 0.5], 2, &mut s);
        assert_eq!(s, [0.5, 0.5]);
    }

    #[test]
    fn ogg_danificado_nao_quebra() {
        assert!(ogg_opus(b"OggS").is_empty());
        let mut lixo = b"OggS\0\x02".to_vec();
        lixo.extend((0..5000u32).map(|i| (i * 31 % 251) as u8));
        lixo.extend(b"OggS\0\0OpusHead");
        ogg_opus(&lixo);
    }

    #[test]
    fn erros_claros() {
        assert_eq!(decodificar(Path::new("nao_existe.ogg")), Err(ErroAudio::NaoEncontrado));
        let p = std::env::temp_dir().join("transcritor_teste_texto.mp3");
        std::fs::write(&p, "isto nao e audio ".repeat(50)).unwrap();
        assert_eq!(decodificar(&p), Err(ErroAudio::Formato));
        std::fs::write(&p, "").unwrap();
        assert_eq!(decodificar(&p), Err(ErroAudio::Vazio));
        let _ = std::fs::remove_file(p);
    }
}
