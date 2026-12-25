// motor-voz: audio (PCM 16 kHz mono float32) -> idioma + texto, com transcribe.cpp.
#include "../comum/protocolo.h"

#include "transcribe.h"
#include "transcribe/langid.h"
#include "transcribe/vad.h"

#include <algorithm>
#include <cmath>
#include <cstring>

static constexpr int HZ = 16000;

static Canal                  g_canal;
static std::atomic<long long> g_atual{ -1 };

static bool abortar(void *) {
    long long c = g_canal.cancelado;
    return c == -2 || c == g_atual;
}

struct Trecho {
    int64_t ini, fim;
};

struct Voz {
    transcribe_model *   modelo = nullptr;
    transcribe_session * sessao = nullptr;
    std::vector<std::string> idiomas;

    bool carregar(const std::string & caminho, bool cpu, int threads) {
        transcribe_model_load_params mp;
        transcribe_model_load_params_init(&mp);
        mp.backend = cpu ? TRANSCRIBE_BACKEND_CPU : TRANSCRIBE_BACKEND_AUTO;
        if (transcribe_model_load_file(caminho.c_str(), &mp, &modelo) != TRANSCRIBE_OK) {
            return false;
        }
        transcribe_session_params sp;
        transcribe_session_params_init(&sp);
        sp.n_threads = threads;
        if (transcribe_session_init(modelo, &sp, &sessao) != TRANSCRIBE_OK) {
            transcribe_model_free(modelo);
            modelo = nullptr;
            return false;
        }
        transcribe_set_abort_callback(sessao, abortar, nullptr);
        transcribe_capabilities c;
        transcribe_capabilities_init(&c);
        if (transcribe_model_get_capabilities(modelo, &c) == TRANSCRIBE_OK) {
            for (int i = 0; i < c.n_languages; i++) {
                idiomas.push_back(c.languages[i]);
            }
        }
        return true;
    }

    bool fala(const std::string & l) const { return std::find(idiomas.begin(), idiomas.end(), l) != idiomas.end(); }

    transcribe_status rodar(const float * pcm, int n, const char * idioma, std::string & texto) {
        transcribe_run_params rp;
        transcribe_run_params_init(&rp);
        rp.timestamps = TRANSCRIBE_TIMESTAMPS_NONE;
        rp.language   = idioma;
        transcribe_status s = transcribe_run(sessao, pcm, n, &rp);
        const char *      t = transcribe_full_text(sessao);
        texto               = t ? t : "";
        return s;
    }
};

// Junta os segmentos de fala em blocos de ate `max_s`, cortando sempre na maior pausa possivel.
static std::vector<Trecho> montar_blocos(const std::vector<Trecho> & fala, double max_s, double primeiro_s) {
    std::vector<Trecho> blocos;
    size_t              i = 0;
    while (i < fala.size()) {
        const double lim = (blocos.empty() ? primeiro_s : max_s) * HZ;
        size_t       j   = i;
        while (j + 1 < fala.size() && (double) (fala[j + 1].fim - fala[i].ini) <= lim &&
               fala[j + 1].ini - fala[j].fim < 3 * HZ) {
            j++;
        }
        // Se ainda ha fala adiante, recua ate a maior pausa na segunda metade do bloco.
        if (j + 1 < fala.size() && j > i) {
            size_t  melhor = j;
            int64_t pausa  = fala[j + 1].ini - fala[j].fim;
            for (size_t k = i; k < j; k++) {
                int64_t p = fala[k + 1].ini - fala[k].fim;
                if ((double) (fala[k].fim - fala[i].ini) > lim * 0.5 && p > pausa) {
                    pausa  = p;
                    melhor = k;
                }
            }
            j = melhor;
        }
        blocos.push_back({ fala[i].ini, fala[j].fim });
        i = j + 1;
    }
    return blocos;
}

static std::vector<Trecho> detectar_fala(transcribe_vad_session * vad, const std::vector<float> & pcm, double max_s,
                                         float limiar) {
    std::vector<Trecho>   r;
    transcribe_vad_params p;
    transcribe_vad_params_init(&p);
    p.threshold      = limiar;
    p.min_speech_ms  = 150;
    p.min_silence_ms = 160;
    p.speech_pad_ms  = 200;
    p.max_speech_ms  = (int) (max_s * 1000);
    if (transcribe_vad_run(vad, pcm.data(), (int) pcm.size(), &p) != TRANSCRIBE_OK) {
        return { { 0, (int64_t) pcm.size() } };
    }
    transcribe_vad_result res;
    transcribe_vad_result_init(&res);
    transcribe_vad_get_result(vad, &res);
    for (int i = 0; i < res.n_segments; i++) {
        transcribe_vad_segment s;
        transcribe_vad_segment_init(&s);
        transcribe_vad_get_segment(vad, i, &s);
        r.push_back({ s.start_sample, s.end_sample });
    }
    return r;
}

static std::string idioma_canonico(const std::string & c) {
    if (c == "iw") return "he";
    if (c == "jw") return "jv";
    if (c == "gl") return "pt";  // o detector confunde portugues com galego
    return c;
}

static bool cirilico(const std::string & c) {
    return c == "ru" || c == "be" || c == "uk" || c == "bg" || c == "mk" || c == "sr";
}

// O texto usa um alfabeto nao latino que o idioma ouvido nao usa?
static bool alfabeto_estranho(const std::string & t, const std::string & idioma) {
    int latinas = 0, outras = 0;
    for (size_t i = 0; i < t.size(); i++) {
        const unsigned char c = (unsigned char) t[i];
        latinas += c < 0x80 && isalpha(c);
        // Grego (CE/CF), cirilico (D0-D3), hebraico (D6/D7), arabe (D8-DB) e CJK (E3 em diante).
        outras += (c >= 0xCE && c <= 0xDB) || (c >= 0xE3 && c <= 0xED) || c == 0xE0;
    }
    const bool usa = cirilico(idioma) || idioma == "ja" || idioma == "zh" || idioma == "ko" || idioma == "ar" ||
                     idioma == "el" || idioma == "he" || idioma == "fa" || idioma == "ur";
    return outras > 0 && outras * 3 > latinas && !usa;
}

struct Palpite {
    std::string codigo;
    float       prob     = 0;
    float       cirilico = 0;  // soma dos idiomas eslavos em cirilico, que o detector confunde entre si
    double      fala_s   = 0;
};

static Palpite identificar(transcribe_langid_session * lid, const std::vector<float> & pcm, const std::vector<Trecho> & fala) {
    // Ate 15 s de fala pura (sem as pausas) bastam.
    Palpite            r;
    std::vector<float> a;
    for (auto & t : fala) {
        const size_t falta = 15 * HZ - a.size();
        const size_t n     = std::min(falta, (size_t) (t.fim - t.ini));
        a.insert(a.end(), pcm.begin() + t.ini, pcm.begin() + t.ini + n);
        if (a.size() >= 15 * HZ) {
            break;
        }
    }
    r.fala_s = (double) a.size() / HZ;
    if (transcribe_langid_run(lid, a.data(), (int) a.size(), nullptr) != TRANSCRIBE_OK) {
        return r;
    }
    for (int i = 0; i < 8; i++) {
        transcribe_langid_candidate c;
        transcribe_langid_candidate_init(&c);
        if (transcribe_langid_get_candidate(lid, i, &c) != TRANSCRIBE_OK || !c.code) {
            break;
        }
        const std::string cod = idioma_canonico(c.code);
        if (i == 0) {
            r.codigo = cod;
            r.prob   = c.p;
        }
        if (cirilico(cod)) {
            r.cirilico += c.p;
        }
    }
    return r;
}

int wmain(int argc, wchar_t ** argv) {
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    Argumentos        arg(argc, argv);
    const std::string p_voz = arg.valor("--voz"), p_extra = arg.valor("--extra");
    bool              cpu     = arg.tem("--cpu");
    const int         threads = arg.valor("--threads").empty() ? nucleos_fisicos() : atoi(arg.valor("--threads").c_str());

    transcribe_log_set([](transcribe_log_level, const char *, void *) {}, nullptr);
    g_canal.iniciar();

    const double t0 = agora_ms();
    transcribe_backend_init_params bp;
    transcribe_backend_init_params_init(&bp);
    if (cpu) {
        bp.allowed_backends = TRANSCRIBE_BACKEND_MASK_CPU;  // nem carrega o driver de video
    }
    if (transcribe_init_backends_ex(&bp) != TRANSCRIBE_OK) {
        g_canal.enviar({ "FALHA", "backend" });
        return 2;
    }

    // Video integrado divide a memoria com o processador e costuma ser mais lento que ele neste modelo:
    // a GPU so e usada quando ha uma placa dedicada (ou com --gpu, para comparar).
    if (!cpu && !arg.tem("--gpu")) {
        bool dedicada = false;
        for (int i = 0; i < transcribe_device_count(); i++) {
            transcribe_device_info d;
            transcribe_device_info_init(&d);
            dedicada |= transcribe_device_get_info(transcribe_device_get(i), &d) == TRANSCRIBE_OK &&
                        d.device_type == TRANSCRIBE_DEVICE_TYPE_GPU;
        }
        cpu = !dedicada;
    }

    // VAD e idioma sao minusculos e ficam sempre na CPU.
    transcribe_model_load_params mp;
    transcribe_model_load_params_init(&mp);
    mp.backend = TRANSCRIBE_BACKEND_CPU;
    transcribe_model *          m_vad = nullptr, *m_lid = nullptr;
    transcribe_vad_session *    vad = nullptr;
    transcribe_langid_session * lid = nullptr;
    transcribe_vad_session_params vsp;
    transcribe_vad_session_params_init(&vsp);
    vsp.n_threads = 1;
    transcribe_langid_session_params lsp;
    transcribe_langid_session_params_init(&lsp);
    lsp.n_threads = threads;
    if (transcribe_model_load_file(arg.valor("--vad").c_str(), &mp, &m_vad) != TRANSCRIBE_OK ||
        transcribe_vad_session_init(m_vad, &vsp, &vad) != TRANSCRIBE_OK ||
        transcribe_model_load_file(arg.valor("--idioma").c_str(), &mp, &m_lid) != TRANSCRIBE_OK ||
        transcribe_langid_session_init(m_lid, &lsp, &lid) != TRANSCRIBE_OK) {
        g_canal.enviar({ "FALHA", "modelo_auxiliar" });
        return 3;
    }
    transcribe_vad_set_abort_callback(vad, abortar, nullptr);
    transcribe_langid_set_abort_callback(lid, abortar, nullptr);

    Voz voz, extra;
    if (!voz.carregar(p_voz, cpu, threads)) {
        g_canal.enviar({ "FALHA", "modelo" });
        return 4;
    }
    {
        // Aquecimento: compila os programas da GPU agora, e nao no primeiro audio.
        std::vector<float> ruido(3 * HZ);
        for (size_t i = 0; i < ruido.size(); i++) {
            ruido[i] = 0.001f * std::sin((float) i * 0.05f);
        }
        std::string lixo;
        voz.rodar(ruido.data(), (int) ruido.size(), "pt", lixo);
    }
    transcribe_device_info di;
    transcribe_device_info_init(&di);
    transcribe_device_get_info(transcribe_model_device(voz.modelo), &di);
    g_canal.enviar({ "PRONTO", di.kind ? di.kind : "cpu", di.description ? di.description : "", num(agora_ms() - t0) });

    Trabalho t;
    while (g_canal.proximo(t)) {
        g_atual           = t.id;
        const std::string id = std::to_string(t.id);
        const double      ti = agora_ms();
        // Opcao: "<idioma|auto>:<segundos por bloco>"
        const size_t      dp     = t.opcao.find(':');
        std::string       pedido = t.opcao.substr(0, dp);
        const double      max_s  = dp == std::string::npos ? 28.0 : std::clamp(atof(t.opcao.c_str() + dp + 1), 4.0, 34.0);
        std::vector<float> pcm(t.dados.size() / sizeof(float));
        memcpy(pcm.data(), t.dados.data(), pcm.size() * sizeof(float));
        t.dados = {};

        // Menos de 0,1 s nao tem fala que possa ser reconhecida.
        std::vector<Trecho> fala;
        if (pcm.size() >= HZ / 10) {
            // Audio de celular: melhor sobrar um pouco de ruido do que perder palavras.
            fala = detectar_fala(vad, pcm, max_s, 0.35f);
            if (fala.empty() && pcm.size() < 15 * HZ) {
                fala = detectar_fala(vad, pcm, max_s, 0.15f);  // recado curto e baixo
            }
        }
        if (abortar(nullptr)) {
            g_canal.enviar({ "CANCELADO", id });
            continue;
        }
        if (fala.empty()) {
            g_canal.enviar({ "VAZIO", id });
            continue;
        }

        // O detector acerta quase sempre com 6 s ou mais de fala, mas erra em audios curtos ou ruidosos, e impor o
        // idioma errado estraga o texto. Na duvida, o reconhecedor decide sozinho e o aplicativo confere pelo texto.
        std::string idioma = pedido;
        std::string dica   = pedido;
        Voz *       v      = &voz;
        float       prob   = 1.0f;
        auto        carregar_extra = [&] {
            return extra.modelo || (!p_extra.empty() && extra.carregar(p_extra, cpu, threads));
        };
        if (pedido == "auto") {
            const Palpite p      = identificar(lid, pcm, fala);
            const bool    longa  = p.fala_s >= 6.0;
            const bool    eslavo = longa && p.cirilico >= 0.7f && !voz.fala(p.codigo);
            const bool    certo  = p.prob >= 0.8f && (longa || p.codigo == "pt");
            idioma               = p.codigo;
            prob                 = longa ? p.prob : std::min(p.prob, 0.5f);
            dica                 = certo && voz.fala(idioma) ? idioma : "";
            if (!voz.fala(idioma) && (certo || eslavo)) {
                v    = &extra;
                dica = certo ? idioma : "";
                prob = std::max(prob, 0.8f);
                if (!certo) {
                    idioma = "ru";
                }
            } else if (!voz.fala(idioma) && p.prob >= 0.5f && carregar_extra()) {
                // Recado curto que parece ser de um idioma raro: so vale se o Whisper, sozinho, concordar.
                std::string lixo;
                const int   n = (int) std::min<int64_t>(fala.back().fim - fala[0].ini, 28 * HZ);
                extra.rodar(pcm.data() + fala[0].ini, n, nullptr, lixo);
                const char * d = transcribe_detected_language(extra.sessao);
                if (d && (idioma == d || (cirilico(idioma) && cirilico(d)))) {
                    v      = &extra;
                    idioma = d;
                    dica   = d;
                    prob   = 0.8f;
                }
            }
        } else if (!voz.fala(idioma)) {
            v = &extra;
        }
        g_canal.enviar({ "IDIOMA", id, idioma, num(prob, 3) });

        // Idioma fora do modelo principal: usa o Whisper pequeno, carregado so quando preciso.
        if (v == &extra) {
            if (!carregar_extra()) {
                g_canal.enviar({ "ERRO", id, "idioma_sem_modelo" });
                continue;
            }
            if (!extra.fala(dica)) {
                dica = "";
            }
        }

        const auto blocos = montar_blocos(fala, max_s, std::min(max_s, 10.0));
        bool       parou = false, falhou = false;
        for (size_t i = 0; i < blocos.size() && !parou && !falhou; i++) {
            const Trecho &    b = blocos[i];
            std::string       texto;
            transcribe_status s = v->rodar(pcm.data() + b.ini, (int) (b.fim - b.ini), dica.empty() ? nullptr : dica.c_str(), texto);
            if (s == TRANSCRIBE_ERR_ABORTED || abortar(nullptr)) {
                parou = true;
                break;
            }
            // Alfabeto que nao combina com o que o detector ouviu (ruido forte): refaz em portugues.
            if (s == TRANSCRIBE_OK && v == &voz && dica.empty() && alfabeto_estranho(texto, idioma)) {
                dica = "pt";
                s    = v->rodar(pcm.data() + b.ini, (int) (b.fim - b.ini), "pt", texto);
            }
            // Bloco truncado ou em repeticao ainda traz texto util; os demais erros sao falha real.
            if (s != TRANSCRIBE_OK && s != TRANSCRIBE_ERR_OUTPUT_TRUNCATED && s != TRANSCRIBE_ERR_OUTPUT_REPETITION) {
                falhou = true;
                break;
            }
            g_canal.enviar({ "PARTE", id, num((double) b.ini * 1000 / HZ), num((double) b.fim * 1000 / HZ),
                             num((double) (i + 1) / (double) blocos.size(), 3), texto });
        }
        if (parou) {
            g_canal.enviar({ "CANCELADO", id });
        } else if (falhou) {
            g_canal.enviar({ "ERRO", id, "processamento" });
        } else {
            g_canal.enviar({ "FIM", id, num(agora_ms() - ti) });
        }
    }
    // Saida imediata: o sistema devolve RAM e memoria de video de uma vez.
    TerminateProcess(GetCurrentProcess(), 0);
}
