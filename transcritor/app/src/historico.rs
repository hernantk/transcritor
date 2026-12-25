//! Historico local em SQLite, com busca por palavras (FTS5) sem diferenciar acentos.

use rusqlite::{params, Connection, Result};
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Registro {
    pub id: i64,
    pub nome: String,
    /// Segundos desde 1970 (UTC).
    pub data: i64,
    pub duracao_ms: i64,
    pub idioma: String,
    pub texto: String,
    /// Texto no idioma do audio; vazio quando ja era portugues.
    pub original: String,
    pub tempo_ms: i64,
}

pub struct Historico(Connection);

impl Historico {
    pub fn abrir(arquivo: &Path) -> Result<Historico> {
        match Self::tentar(arquivo) {
            Ok(h) => Ok(h),
            Err(_) if arquivo.exists() => {
                // Banco danificado: guarda uma copia e comeca outro, em vez de impedir o uso do programa.
                let _ = std::fs::rename(arquivo, arquivo.with_extension("danificado.db"));
                Self::tentar(arquivo)
            }
            Err(e) => Err(e),
        }
    }

    fn tentar(arquivo: &Path) -> Result<Historico> {
        let c = Connection::open(arquivo)?;
        c.busy_timeout(std::time::Duration::from_secs(3))?;
        // secure_delete: o texto apagado e sobrescrito no disco, nao apenas marcado como livre.
        c.execute_batch(
            "PRAGMA journal_mode=TRUNCATE;
             PRAGMA synchronous=NORMAL;
             PRAGMA secure_delete=ON;
             CREATE TABLE IF NOT EXISTS itens(
                id INTEGER PRIMARY KEY, nome TEXT NOT NULL, data INTEGER NOT NULL, duracao_ms INTEGER NOT NULL,
                idioma TEXT NOT NULL, texto TEXT NOT NULL, original TEXT NOT NULL, tempo_ms INTEGER NOT NULL);
             CREATE VIRTUAL TABLE IF NOT EXISTS busca USING fts5(
                nome, texto, original, content='itens', content_rowid='id', tokenize=\"unicode61 remove_diacritics 2\");
             INSERT INTO busca(busca, rank) VALUES('secure-delete', 1);
             CREATE TRIGGER IF NOT EXISTS itens_i AFTER INSERT ON itens BEGIN
                INSERT INTO busca(rowid, nome, texto, original) VALUES(new.id, new.nome, new.texto, new.original); END;
             CREATE TRIGGER IF NOT EXISTS itens_d AFTER DELETE ON itens BEGIN
                INSERT INTO busca(busca, rowid, nome, texto, original)
                VALUES('delete', old.id, old.nome, old.texto, old.original); END;",
        )?;
        Ok(Historico(c))
    }

    pub fn inserir(&self, r: &Registro) -> Result<i64> {
        self.0.execute(
            "INSERT INTO itens(nome, data, duracao_ms, idioma, texto, original, tempo_ms) VALUES(?,?,?,?,?,?,?)",
            params![r.nome, r.data, r.duracao_ms, r.idioma, r.texto, r.original, r.tempo_ms],
        )?;
        Ok(self.0.last_insert_rowid())
    }

    /// Mais recentes primeiro. A busca exige todas as palavras e aceita palavras incompletas.
    pub fn listar(&self, busca: &str, limite: usize) -> Result<Vec<Registro>> {
        let q = consulta(busca);
        let sql = format!(
            "SELECT id, nome, data, duracao_ms, idioma, texto, original, tempo_ms FROM itens {} ORDER BY id DESC LIMIT {limite}",
            if q.is_empty() { "WHERE ?1 = ''" } else { "WHERE id IN (SELECT rowid FROM busca WHERE busca MATCH ?1)" }
        );
        let mut s = self.0.prepare(&sql)?;
        let r = s.query_map([q], |l| {
            Ok(Registro {
                id: l.get(0)?,
                nome: l.get(1)?,
                data: l.get(2)?,
                duracao_ms: l.get(3)?,
                idioma: l.get(4)?,
                texto: l.get(5)?,
                original: l.get(6)?,
                tempo_ms: l.get(7)?,
            })
        })?;
        r.collect()
    }

    pub fn apagar(&self, id: i64) -> Result<()> {
        self.0.execute("DELETE FROM itens WHERE id=?", [id]).map(|_| ())
    }

    pub fn apagar_tudo(&self) -> Result<()> {
        self.0.execute_batch("DELETE FROM itens; VACUUM;")
    }
}

/// Transforma o que foi digitado em consulta FTS5 segura: `reunião amanh` vira `"reunião"* "amanh"*`.
fn consulta(b: &str) -> String {
    b.split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .map(|p| format!("\"{p}\"*"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod testes {
    use super::*;

    fn novo(nome: &str, texto: &str, original: &str) -> Registro {
        Registro { nome: nome.into(), texto: texto.into(), original: original.into(), ..Default::default() }
    }

    #[test]
    fn busca_e_apaga() {
        let h = Historico::tentar(Path::new(":memory:")).unwrap();
        let a = h.inserir(&novo("PTT-1.opus", "A reunião ficou para amanhã às três.", "")).unwrap();
        let b = h.inserir(&novo("PTT-2.opus", "Comprei pão e leite.", "I bought bread and milk.")).unwrap();
        let ids = |q: &str| h.listar(q, 10).unwrap().iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(""), [b, a]);
        assert_eq!(ids("reuniao"), [a], "sem acento");
        assert_eq!(ids("REUNI amanh"), [a], "palavras incompletas");
        assert_eq!(ids("bread"), [b], "texto original");
        assert_eq!(ids("ptt"), [b, a], "nome do arquivo");
        assert_eq!(ids("reunião leite"), [] as [i64; 0], "todas as palavras");
        assert_eq!(ids("\"' OR * ("), [] as [i64; 0], "simbolos nao quebram a busca");
        h.apagar(a).unwrap();
        assert_eq!(ids("reuniao"), [] as [i64; 0]);
        h.apagar_tudo().unwrap();
        assert!(ids("").is_empty());
    }

    #[test]
    fn banco_danificado_e_substituido() {
        let p = std::env::temp_dir().join("transcritor_teste_ruim.db");
        let _ = std::fs::remove_file(p.with_extension("danificado.db"));
        std::fs::write(&p, vec![7u8; 9000]).unwrap();
        let h = Historico::abrir(&p).unwrap();
        h.inserir(&novo("a", "b", "")).unwrap();
        drop(h);
        assert!(p.with_extension("danificado.db").exists());
        let _ = std::fs::remove_file(p.with_extension("danificado.db"));
        let _ = std::fs::remove_file(p);
    }
}
