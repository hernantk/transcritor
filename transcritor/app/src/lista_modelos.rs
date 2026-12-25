pub const MODELOS: &[Modelo] = &[
    Modelo {
        arquivo: VOZ_RAPIDO,
        url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q4_K_M.gguf",
        sha256: "96685bb54510d43e6cd7c729d02931a232466721cc4de3cec5d5d4f3438bcf81",
        bytes: 334_728_224,
        grupo: Grupo::Rapido,
    },
    Modelo {
        arquivo: VOZ_PRECISO,
        url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q8_0.gguf",
        sha256: "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89",
        bytes: 527_797_280,
        grupo: Grupo::Preciso,
    },
    Modelo {
        arquivo: TRADUCAO,
        url: "https://huggingface.co/mradermacher/Hy-MT3-1.8B-i1-GGUF/resolve/cd6e3cb93f4c2d90bcc474d1f2fd95ec2d52c2af/Hy-MT3-1.8B.i1-IQ4_XS.gguf",
        sha256: "31e14daaed137a05c4ff1240e8d4a06eb4ebfa94544389464602634adcbc9db1",
        bytes: 1_033_860_928,
        grupo: Grupo::Traducao,
    },
    Modelo {
        arquivo: VOZ_EXTRA,
        url: "https://huggingface.co/handy-computer/whisper-small-gguf/resolve/4afdc7942ecf1997f359deae48a63506b062eac4/whisper-small-Q4_K_M.gguf",
        sha256: "b204d2005a3e5d4fe6153bd61e5e8b32e757ff7b017ac8f61c6f051c2f80e939",
        bytes: 171_630_656,
        grupo: Grupo::Traducao,
    },
];
