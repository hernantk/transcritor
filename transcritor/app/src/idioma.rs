//! Decide o idioma final do audio, combinando o detector por som com o proprio texto.
//!
//! O que importa para o usuario e saber se o texto ja esta em portugues. O detector por som e otimo com
//! 6 s ou mais de fala, mas fraco em recados curtos e com ruido; o texto resolve esses casos.

use whatlang::{Detector, Lang, Script};

/// Idiomas do reconhecedor principal que usam o alfabeto latino.
const LATINOS: &[(Lang, &str)] = &[
    (Lang::Por, "pt"),
    (Lang::Eng, "en"),
    (Lang::Spa, "es"),
    (Lang::Fra, "fr"),
    (Lang::Deu, "de"),
    (Lang::Ita, "it"),
    (Lang::Nld, "nl"),
    (Lang::Pol, "pl"),
    (Lang::Vie, "vi"),
];

/// Palavras muito frequentes e pouco ambiguas: decidem frases curtas melhor que estatistica de letras.
const FREQUENTES: &[(&str, &str)] = &[
    ("pt", "que não nao você voce eu ele ela isso é uma um para com pra pro tá está então mas muito aqui lá gente meu minha seu sua da do das dos na no nas nos ao em foi era tem tinha sei vai vou aí né também já mais como quando porque os as ou estão são pelo pela obrigado oi bom boa dia"),
    ("en", "the and you that is was for are with have this it's i'm don't but not they from we be my your what there he she of to in on it how when year would about just so will an at or if"),
    ("es", "que el la los las y en un una es no se por con para pero está muy yo tú usted hoy del al lo su como más cuando porque este esta eso hay vale bueno gracias fue ha qué sí también donde hola son"),
    ("fr", "le la les de des et est une un que qui dans pour pas je tu il elle nous vous on ce cette mais avec sur c'est j'ai du au plus être sont très bien oui bonjour ça ne par"),
    ("de", "der die das und ist ich nicht du sie wir ein eine es zu mit auf für von den dem im auch aber wie was so ja nein war sind haben noch bei nach wenn"),
    ("it", "il la che di è un una non per con sono ma mi ti si ho hai questo questa gli le del della nel anche come più perché ciao grazie se lo i avete dalla alla agli"),
    ("nl", "de het een en is ik je niet van dat dit met voor op aan zijn was maar ook wel hij zij we wij naar er nog heb hebben als om bij"),
    ("pl", "nie się to jest i w na że z do jak ale co tak ja ty on ona mam był jestem za od po dla czy już tylko"),
    ("vi", "là và của tôi bạn không có được này cho một những các với anh em ở người đã sẽ đi thì mà"),
];

/// Idioma com mais palavras frequentes e a vantagem sobre o segundo colocado.
fn por_palavras(texto: &str) -> Option<(&'static str, usize)> {
    let min = texto.to_lowercase().replace('\u{2019}', "'");
    let palavras: Vec<&str> = min.split(|c: char| !c.is_alphabetic() && c != '\'').filter(|p| !p.is_empty()).collect();
    let mut notas: Vec<(usize, &'static str)> = FREQUENTES
        .iter()
        .map(|(c, lista)| (palavras.iter().filter(|p| lista.split(' ').any(|l| l == **p)).count(), *c))
        .collect();
    notas.sort_by(|a, b| b.0.cmp(&a.0));
    (notas[0].0 > notas[1].0).then_some((notas[0].1, notas[0].0 - notas[1].0))
}

/// `som` e `prob` vem do motor de voz. Na duvida, o resultado e portugues: nao traduzir a toa.
pub fn decidir(som: &str, prob: f32, texto: &str) -> String {
    let letras = texto.chars().filter(|c| c.is_alphabetic()).count();
    if letras == 0 {
        return "pt".into();
    }
    // Alfabetos proprios denunciam o idioma na hora.
    if let Some(s) = whatlang::detect_script(texto) {
        let kana = texto.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c));
        let por_alfabeto = match s {
            _ if kana => "ja",
            Script::Mandarin => "zh",
            Script::Hangul => "ko",
            Script::Arabic => "ar",
            Script::Greek => "el",
            Script::Hebrew => "he",
            Script::Cyrillic => "ru",
            _ => "",
        };
        if !por_alfabeto.is_empty() {
            // Persa e arabe, ucraniano e russo etc. dividem o alfabeto: o som desempata.
            let mesmo = match por_alfabeto {
                "ar" => ["ar", "fa", "ur", "ps", "sd"].contains(&som),
                "ru" => ["ru", "uk", "be", "bg", "mk", "sr", "kk", "mn", "tg"].contains(&som),
                _ => false,
            };
            return if mesmo && prob >= 0.8 { som.into() } else { por_alfabeto.into() };
        }
        if s != Script::Latin {
            return som.into();
        }
    }
    // Idioma fora da lista (sueco, turco...) reconhecido com certeza pelo som.
    if prob >= 0.8 && !LATINOS.iter().any(|(_, c)| *c == som) {
        return som.into();
    }
    let palavras = por_palavras(texto);
    let lista: Vec<Lang> = LATINOS.iter().map(|(l, _)| *l).collect();
    let letra = Detector::with_allowlist(lista).detect(texto).map(|i| {
        (LATINOS.iter().find(|(l, _)| *l == i.lang()).map_or("pt", |(_, c)| *c), i.confidence())
    });
    if prob >= 0.8 {
        // Som confiante: so um texto longo e claro, pelos dois criterios, o contraria.
        return match (palavras, letra) {
            (Some((p, v)), Some((l, c))) if p == l && v >= 4 && c >= 0.9 && letras >= 60 => p.into(),
            _ => som.into(),
        };
    }
    match (palavras, letra) {
        (Some((p, v)), _) if v >= 2 || p == som => p.into(),
        (Some((p, _)), Some((l, _))) if p == l => p.into(),
        // Nenhuma palavra conhecida: vale o acordo entre som e letras.
        (None, Some((l, _))) if l == som => l.into(),
        (_, Some((l, c))) if letras >= 25 && c >= 0.9 => l.into(),
        // O som mais provavel (mesmo incerto) desempata, se a prob. bruta chegou perto da maioria.
        (None, _) if prob >= 0.45 && LATINOS.iter().any(|(_, c)| *c == som) => som.into(),
        _ => "pt".into(),
    }
}

pub fn nome(codigo: &str) -> &str {
    NOMES.iter().find(|(c, _)| *c == codigo).map_or("outro idioma", |(_, n)| *n)
}

/// Opcoes de "Refazer em outro idioma", na ordem em que aparecem.
pub const ESCOLHAS: &[&str] = &["auto", "pt", "en", "es", "fr", "de", "it", "nl", "pl", "el", "ar", "zh", "ja", "ko", "vi", "ru", "uk", "he", "tr", "hi"];

pub const NOMES: &[(&str, &str)] = &[
    ("auto", "Automático"), ("pt", "Português"), ("en", "Inglês"), ("es", "Espanhol"), ("fr", "Francês"), ("de", "Alemão"),
    ("it", "Italiano"), ("nl", "Holandês"), ("pl", "Polonês"), ("el", "Grego"), ("ar", "Árabe"), ("zh", "Chinês"),
    ("ja", "Japonês"), ("ko", "Coreano"), ("vi", "Vietnamita"), ("ru", "Russo"), ("uk", "Ucraniano"), ("be", "Bielorrusso"),
    ("bg", "Búlgaro"), ("mk", "Macedônio"), ("sr", "Sérvio"), ("he", "Hebraico"), ("tr", "Turco"), ("hi", "Hindi"),
    ("ur", "Urdu"), ("fa", "Persa"), ("bn", "Bengali"), ("ta", "Tâmil"), ("te", "Telugu"), ("mr", "Marata"), ("gu", "Guzerate"),
    ("pa", "Punjabi"), ("th", "Tailandês"), ("id", "Indonésio"), ("ms", "Malaio"), ("tl", "Filipino"), ("sv", "Sueco"),
    ("no", "Norueguês"), ("nn", "Norueguês"), ("da", "Dinamarquês"), ("fi", "Finlandês"), ("is", "Islandês"), ("et", "Estoniano"),
    ("lv", "Letão"), ("lt", "Lituano"), ("cs", "Tcheco"), ("sk", "Eslovaco"), ("sl", "Esloveno"), ("hr", "Croata"),
    ("bs", "Bósnio"), ("sq", "Albanês"), ("ro", "Romeno"), ("hu", "Húngaro"), ("ca", "Catalão"), ("eu", "Basco"),
    ("oc", "Occitano"), ("la", "Latim"), ("ka", "Georgiano"), ("hy", "Armênio"), ("az", "Azerbaijano"), ("kk", "Cazaque"),
    ("uz", "Uzbeque"), ("mn", "Mongol"), ("km", "Khmer"), ("lo", "Laosiano"), ("my", "Birmanês"), ("ne", "Nepalês"),
    ("si", "Cingalês"), ("sw", "Suaíli"), ("so", "Somali"), ("am", "Amárico"), ("ht", "Crioulo haitiano"), ("af", "Africâner"),
];

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn casos_reais_curtos() {
        // Som errado, vindo das medicoes, com texto claro.
        assert_eq!(decidir("bg", 0.5, "Você pode optar, você pode."), "pt");
        assert_eq!(decidir("la", 0.5, "Between one fifty and two hundred copies were."), "en");
        assert_eq!(decidir("mt", 0.48, "Hoy en día las personas viajan mucho más."), "es");
        assert_eq!(decidir("ca", 0.5, "Okay."), "pt");
        assert_eq!(decidir("", 0.0, ""), "pt");
        assert_eq!(decidir("ko", 0.5, "3列車の数が"), "ja");
        assert_eq!(decidir("uk", 0.9, "Привіт, як справи?"), "uk");
        assert_eq!(decidir("es", 0.95, "Vale, nos vemos luego."), "es");
        assert_eq!(decidir("es", 0.85, "Então a gente combinou de se encontrar amanhã na casa da minha mãe, você também não vai?"), "pt");
        assert_eq!(decidir("sv", 0.95, "Jag kommer lite senare idag."), "sv");
    }

    /// Medicao com os resultados do motor: TRANSCRITOR_MEDIR aponta para os arquivos JSON.
    #[test]
    fn medir_acertos() {
        let Ok(arqs) = std::env::var("TRANSCRITOR_MEDIR") else { return };
        for a in arqs.split(';') {
            let j: serde_json::Value = serde_json::from_slice(&std::fs::read(a).unwrap()).unwrap();
            let mut conta = std::collections::BTreeMap::<String, (u32, u32)>::new();
            for (k, v) in j.as_object().unwrap() {
                let (certo, texto) = (v["l"].as_str().unwrap(), v["t"].as_str().unwrap());
                if texto.trim().is_empty() {
                    continue;
                }
                let i = decidir(v["i"].as_str().unwrap_or(""), v["p"].as_f64().unwrap_or(0.0) as f32, texto);
                let g = k.split('/').rev().find(|p| !p.ends_with(".wav") && *p != "w").unwrap_or("").to_string();
                let c = conta.entry(g).or_default();
                c.1 += 1;
                if i == certo {
                    c.0 += 1;
                } else {
                    println!("  {certo} -> {i} (som {} {}) {}", v["i"], v["p"], texto.chars().take(80).collect::<String>());
                }
            }
            println!("{a}: {conta:?}");
        }
    }
}
