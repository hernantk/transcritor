// motor-traducao: texto em qualquer idioma -> portugues do Brasil, com llama.cpp + Hy-MT3.
#include "../comum/protocolo.h"

#include "ggml-backend.h"
#include "llama.h"

#include <algorithm>
#include <cstring>

static Canal                  g_canal;
static std::atomic<long long> g_atual{ -1 };

static bool abortar(void *) {
    long long c = g_canal.cancelado;
    return c == -2 || c == g_atual;
}

struct Tradutor {
    llama_model *       modelo = nullptr;
    llama_context *     ctx    = nullptr;
    const llama_vocab * vocab  = nullptr;
    std::string         gabarito;

    bool carregar(const std::string & caminho, bool cpu, int threads) {
        llama_model_params mp = llama_model_default_params();
        mp.n_gpu_layers       = cpu ? 0 : -1;
        modelo                = llama_model_load_from_file(caminho.c_str(), mp);
        if (!modelo) {
            return false;
        }
        vocab                   = llama_model_get_vocab(modelo);
        llama_context_params cp = llama_context_default_params();
        cp.n_ctx                = 3072;
        cp.n_batch              = 1024;
        cp.n_ubatch             = 512;
        cp.n_threads            = threads;
        cp.n_threads_batch      = threads;
        cp.no_perf              = true;
        cp.abort_callback       = abortar;
        ctx                     = llama_init_from_model(modelo, cp);
        const char * g          = llama_model_chat_template(modelo, nullptr);
        gabarito                = g ? g : "";
        return ctx != nullptr;
    }

    std::vector<llama_token> tokens(const std::string & s, bool especiais) const {
        std::vector<llama_token> t(s.size() + 16);
        int n = llama_tokenize(vocab, s.data(), (int) s.size(), t.data(), (int) t.size(), false, especiais);
        t.resize(n > 0 ? n : 0);
        return t;
    }

    std::string prompt(const std::string & texto) const {
        const std::string pedido =
            "Translate the following text into Brazilian Portuguese. Note that you should only output the translated "
            "result without any additional explanation:\n\n" + texto;
        llama_chat_message m{ "user", pedido.c_str() };
        std::string        b(pedido.size() + 512, '\0');
        int n = llama_chat_apply_template(gabarito.c_str(), &m, 1, true, b.data(), (int) b.size());
        if (n <= 0 || n > (int) b.size()) {
            return pedido;
        }
        b.resize(n);
        return b;
    }

    // Devolve 0 = ok, 1 = cancelado, 2 = erro. `emitir` recebe texto UTF-8 sempre completo.
    template <typename F> int traduzir(const std::string & texto, F emitir) {
        llama_memory_clear(llama_get_memory(ctx), true);
        auto      p      = tokens(prompt(texto), true);
        const int limite = std::min<int>((int) p.size() * 3 + 64, (int) llama_n_ctx(ctx) - (int) p.size() - 8);
        if (p.empty() || limite < 16) {
            return 2;
        }
        for (size_t i = 0; i < p.size(); i += 1024) {
            const int n = (int) std::min<size_t>(1024, p.size() - i);
            const int r = llama_decode(ctx, llama_batch_get_one(p.data() + i, n));
            if (r) {
                return abortar(nullptr) ? 1 : 2;
            }
        }
        llama_sampler * s = llama_sampler_chain_init(llama_sampler_chain_default_params());
        llama_sampler_chain_add(s, llama_sampler_init_penalties(llama_vocab_n_tokens(vocab), 64, 1.05f, 0.0f, 0.0f));
        llama_sampler_chain_add(s, llama_sampler_init_greedy());
        std::string pend;
        int         r = 0;
        for (int i = 0; i < limite; i++) {
            llama_token t = llama_sampler_sample(s, ctx, -1);
            // Todo token de controle encerra a resposta: algumas copias do modelo declaram o fim errado.
            if (llama_vocab_is_eog(vocab, t) || llama_vocab_is_control(vocab, t)) {
                break;
            }
            char b[256];
            int  n = llama_token_to_piece(vocab, t, b, sizeof(b), 0, false);
            if (n > 0) {
                pend.append(b, n);
                size_t c = completo(pend);
                if (c) {
                    emitir(pend.substr(0, c));
                    pend.erase(0, c);
                }
            }
            if (llama_decode(ctx, llama_batch_get_one(&t, 1))) {
                r = abortar(nullptr) ? 1 : 2;
                break;
            }
        }
        llama_sampler_free(s);
        return r;
    }

    // Quantos bytes formam caracteres UTF-8 inteiros.
    static size_t completo(const std::string & s) {
        size_t n = s.size();
        for (size_t v = 1; v <= 3 && v <= n; v++) {
            unsigned char c = (unsigned char) s[n - v];
            if (c >= 0xC0) {
                size_t precisa = c >= 0xF0 ? 4 : c >= 0xE0 ? 3 : 2;
                return precisa > v ? n - v : n;
            }
            if (c < 0x80) {
                break;
            }
        }
        return n;
    }
};

// Parte textos longos em pedacos de ate ~900 bytes, em fim de frase quando possivel.
static std::vector<std::string> dividir(const std::string & s) {
    std::vector<std::string> r;
    const size_t             max = 900;
    size_t                   i   = 0;
    while (i < s.size()) {
        if (s.size() - i <= max) {
            r.push_back(s.substr(i));
            break;
        }
        size_t corte = 0, espaco = 0;
        for (size_t k = i; k < i + max; k++) {
            const char c = s[k];
            if ((c == '.' || c == '?' || c == '!' || c == '\n') && (k + 1 >= s.size() || s[k + 1] == ' ' || c == '\n')) {
                corte = k + 1;
            }
            if (c == ' ') {
                espaco = k + 1;
            }
            // Pontuacao CJK de largura cheia: 。 ！ ？
            if (k + 2 < s.size() && (!memcmp(&s[k], "\xE3\x80\x82", 3) || !memcmp(&s[k], "\xEF\xBC\x81", 3) ||
                                     !memcmp(&s[k], "\xEF\xBC\x9F", 3))) {
                corte = k + 3;
            }
        }
        size_t fim = corte > i ? corte : espaco > i ? espaco : i + max;
        while (fim < s.size() && ((unsigned char) s[fim] & 0xC0) == 0x80) {
            fim++;
        }
        r.push_back(s.substr(i, fim - i));
        i = fim;
    }
    return r;
}

int wmain(int argc, wchar_t ** argv) {
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    Argumentos arg(argc, argv);
    const bool cpu     = arg.tem("--cpu");
    const int  threads = arg.valor("--threads").empty() ? nucleos_fisicos() : atoi(arg.valor("--threads").c_str());
    if (!arg.tem("--registro")) {
        llama_log_set([](ggml_log_level, const char *, void *) {}, nullptr);
    }
    g_canal.iniciar();

    const double t0 = agora_ms();
    // Os modulos de CPU ficam ao lado do executavel; o da GPU fica em gpu\\ e so e carregado se for usado,
    // para que um driver de video com defeito nao impeca o modo CPU.
    ggml_backend_load_all();
    if (!cpu) {
        wchar_t exe[2048];
        GetModuleFileNameW(nullptr, exe, 2048);
        std::string dll = utf8(exe);
        dll             = dll.substr(0, dll.find_last_of('\\')) + "\\gpu\\ggml-vulkan.dll";
        ggml_backend_load(dll.c_str());
    }
    Tradutor tr;
    if (!tr.carregar(arg.valor("--modelo"), cpu, threads)) {
        g_canal.enviar({ "FALHA", "modelo" });
        return 4;
    }
    tr.traduzir("Hi.", [](const std::string &) {});  // aquecimento
    std::string nome = "cpu", desc;
    if (!cpu) {
        for (size_t i = 0; i < ggml_backend_dev_count(); i++) {
            auto * d = ggml_backend_dev_get(i);
            if (ggml_backend_dev_type(d) == GGML_BACKEND_DEVICE_TYPE_GPU ||
                ggml_backend_dev_type(d) == GGML_BACKEND_DEVICE_TYPE_IGPU) {
                nome = "vulkan";
                desc = ggml_backend_dev_description(d);
                break;
            }
        }
    }
    g_canal.enviar({ "PRONTO", nome, desc, num(agora_ms() - t0) });

    Trabalho t;
    while (g_canal.proximo(t)) {
        g_atual              = t.id;
        const std::string id = std::to_string(t.id);
        const double      ti = agora_ms();
        const auto        ps = dividir(std::string(t.dados.begin(), t.dados.end()));
        int               r  = 0;
        for (size_t i = 0; i < ps.size() && !r; i++) {
            if (i) {
                g_canal.enviar({ "PARTE", id, " " });
            }
            bool inicio = true;
            r           = tr.traduzir(ps[i], [&](std::string s) {
                if (inicio) {
                    s.erase(0, s.find_first_not_of(" \n"));
                    if (s.empty()) {
                        return;
                    }
                    inicio = false;
                }
                g_canal.enviar({ "PARTE", id, s });
            });
        }
        if (r == 1) {
            g_canal.enviar({ "CANCELADO", id });
        } else if (r == 2) {
            g_canal.enviar({ "ERRO", id, "processamento" });
        } else {
            g_canal.enviar({ "FIM", id, num(agora_ms() - ti) });
        }
    }
    TerminateProcess(GetCurrentProcess(), 0);
}
