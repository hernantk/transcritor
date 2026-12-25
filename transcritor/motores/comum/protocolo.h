// Protocolo dos motores: comandos em stdin, respostas em stdout (UTF-8, uma por linha).
//
//   T <id> <opcao> <n_bytes>\n<n_bytes de dados>   novo trabalho
//   C <id>\n                                       cancela o trabalho <id>
//   fim de stdin                                   encerra o processo
//
// Respostas: campos separados por TAB; \n, \t e \\ sao escapados.
#pragma once
#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <fcntl.h>
#include <io.h>
#include <atomic>
#include <condition_variable>
#include <cstdarg>
#include <cstdio>
#include <deque>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

struct Trabalho {
    long long         id = 0;
    std::string       opcao;
    std::vector<char> dados;
};

class Canal {
  public:
    std::atomic<long long> cancelado{ -1 };

    void iniciar() {
        _setmode(_fileno(stdin), _O_BINARY);
        _setmode(_fileno(stdout), _O_BINARY);
        std::thread([this] { ler(); }).detach();
    }

    // Bloqueia ate chegar um trabalho. Retorna false quando o programa principal fechou o canal.
    bool proximo(Trabalho & t) {
        std::unique_lock<std::mutex> l(m_);
        cv_.wait(l, [this] { return fim_ || !fila_.empty(); });
        if (fila_.empty()) {
            return false;
        }
        t = std::move(fila_.front());
        fila_.pop_front();
        return true;
    }

    static void enviar(const std::vector<std::string> & campos) {
        std::string s;
        for (size_t i = 0; i < campos.size(); i++) {
            if (i) {
                s += '\t';
            }
            for (char c : campos[i]) {
                switch (c) {
                    case '\n': s += "\\n"; break;
                    case '\r': break;
                    case '\t': s += "\\t"; break;
                    case '\\': s += "\\\\"; break;
                    default: s += c;
                }
            }
        }
        s += '\n';
        fwrite(s.data(), 1, s.size(), stdout);
        fflush(stdout);
    }

  private:
    void ler() {
        std::string linha;
        for (;;) {
            linha.clear();
            int c;
            while ((c = fgetc(stdin)) != EOF && c != '\n') {
                linha += (char) c;
            }
            if (c == EOF) {
                break;
            }
            if (linha.rfind("C ", 0) == 0) {
                cancelado = atoll(linha.c_str() + 2);
                continue;
            }
            char      opcao[64] = { 0 };
            long long id = 0, n = 0;
            if (sscanf_s(linha.c_str(), "T %lld %63s %lld", &id, opcao, (unsigned) sizeof(opcao), &n) != 3 || n < 0 ||
                n > (1LL << 31)) {
                break;  // canal corrompido: sair e deixar o programa principal reiniciar o motor
            }
            Trabalho t;
            t.id    = id;
            t.opcao = opcao;
            t.dados.resize((size_t) n);
            if (n && fread(t.dados.data(), 1, (size_t) n, stdin) != (size_t) n) {
                break;
            }
            std::lock_guard<std::mutex> l(m_);
            fila_.push_back(std::move(t));
            cv_.notify_one();
        }
        // O programa principal fechou ou caiu: nao deixar o motor orfao no meio de um calculo.
        cancelado = -2;
        {
            std::lock_guard<std::mutex> l(m_);
            fila_.clear();
            fim_ = true;
        }
        cv_.notify_all();
    }

    std::mutex              m_;
    std::condition_variable cv_;
    std::deque<Trabalho>    fila_;
    bool                    fim_ = false;
};

inline std::string utf8(const wchar_t * w) {
    int n = WideCharToMultiByte(CP_UTF8, 0, w, -1, nullptr, 0, nullptr, nullptr);
    if (n <= 1) {
        return {};
    }
    std::string s((size_t) n - 1, '\0');
    WideCharToMultiByte(CP_UTF8, 0, w, -1, s.data(), n, nullptr, nullptr);
    return s;
}

struct Argumentos {
    std::vector<std::string> a;

    Argumentos(int argc, wchar_t ** argv) {
        for (int i = 1; i < argc; i++) {
            a.push_back(utf8(argv[i]));
        }
    }

    std::string valor(const char * nome) const {
        for (size_t i = 0; i + 1 < a.size(); i++) {
            if (a[i] == nome) {
                return a[i + 1];
            }
        }
        return {};
    }

    bool tem(const char * nome) const {
        for (auto & x : a) {
            if (x == nome) {
                return true;
            }
        }
        return false;
    }
};

// Nucleos fisicos: hyperthreading nao ajuda (e costuma atrapalhar) o ggml.
inline int nucleos_fisicos() {
    DWORD n = 0;
    GetLogicalProcessorInformationEx(RelationProcessorCore, nullptr, &n);
    std::vector<char> b(n);
    if (!n || !GetLogicalProcessorInformationEx(RelationProcessorCore, (PSYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX) b.data(),
                                                &n)) {
        return 4;
    }
    int  nucleos = 0, rapidos = 0;
    BYTE maior = 0;
    for (int passo = 0; passo < 2; passo++) {
        for (DWORD o = 0; o < n;) {
            auto * p = (PSYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX) (b.data() + o);
            if (passo == 0) {
                nucleos++;
                maior = std::max(maior, p->Processor.EfficiencyClass);
            } else if (p->Processor.EfficiencyClass == maior) {
                rapidos++;
            }
            o += p->Size;
        }
    }
    // Processador hibrido: usar so os nucleos rapidos, desde que sejam pelo menos quatro.
    int r = (maior > 0 && rapidos >= 4) ? rapidos : nucleos;
    return r < 1 ? 1 : (r > 8 ? 8 : r);
}

inline double agora_ms() {
    static const double f = [] {
        LARGE_INTEGER q;
        QueryPerformanceFrequency(&q);
        return 1000.0 / (double) q.QuadPart;
    }();
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return (double) t.QuadPart * f;
}

inline std::string num(double v, int casas = 0) {
    char b[64];
    snprintf(b, sizeof(b), "%.*f", casas, v);
    return b;
}
