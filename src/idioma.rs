//! Textos no idioma do Mac. No código eles ficam em português, dentro de `t!`; as traduções
//! moram em src/textos.tsv, uma coluna por idioma. Quem usa outro idioma vê em inglês.

use std::collections::HashMap;
use std::fmt::{Display, Write};
use std::sync::OnceLock;

use objc2_foundation::{NSArray, NSBundle, NSLocale, NSString};

static TABELA: &str = include_str!("textos.tsv");

struct Idioma {
    codigo: &'static str,
    decimal: String,
    textos: HashMap<&'static str, &'static str>,
}

/// Texto traduzido. Com argumentos, cada `{}` recebe o próximo.
macro_rules! t {
    ($texto:literal) => { $crate::idioma::texto($texto) };
    ($texto:literal, $($valor:expr),+ $(,)?) => { $crate::idioma::montar($crate::idioma::texto($texto), &[$(&$valor),+]) };
}

fn idiomas() -> impl Iterator<Item = &'static str> {
    TABELA.lines().next().unwrap_or_default().split('\t')
}

fn atual() -> &'static Idioma {
    static ATUAL: OnceLock<Idioma> = OnceLock::new();
    ATUAL.get_or_init(|| {
        // Os testes conferem os textos em português, seja qual for o Mac.
        if cfg!(test) {
            return ler("pt", ",".into());
        }
        let locale = NSLocale::currentLocale();
        ler(&preferido(), locale.decimalSeparator().to_string())
    })
}

/// O primeiro idioma da lista do Mac que o Respiro fala. Vale também o que for escolhido só para
/// ele em Ajustes, Idioma e Região, Aplicativos.
fn preferido() -> String {
    // O primeiro da lista é o que o macOS devolve quando nenhum serve.
    let ordem: Vec<_> = ["en"].into_iter().chain(idiomas().filter(|i| *i != "en")).map(NSString::from_str).collect();
    let achados = NSBundle::preferredLocalizationsFromArray_forPreferences(&NSArray::from_retained_slice(&ordem), Some(&NSLocale::preferredLanguages()));
    achados.firstObject().map_or("en".into(), |i| i.to_string())
}

fn ler(codigo: &str, decimal: String) -> Idioma {
    let coluna = idiomas().position(|i| i == codigo).unwrap_or(1);
    let mut textos = HashMap::new();
    if coluna > 0 {
        for linha in TABELA.lines().skip(1) {
            let mut partes = linha.split('\t');
            if let (Some(pt), Some(traduzido)) = (partes.next(), partes.nth(coluna - 1)) {
                textos.insert(pt, traduzido);
            }
        }
    }
    Idioma { codigo: idiomas().nth(coluna).unwrap_or("en"), decimal, textos }
}

#[cfg(feature = "oficina")]
pub fn codigo() -> &'static str {
    atual().codigo
}

pub fn texto(pt: &'static str) -> &'static str {
    atual().textos.get(pt).copied().unwrap_or(pt)
}

pub fn montar(modelo: &str, valores: &[&dyn Display]) -> String {
    let mut saida = String::with_capacity(modelo.len() + 16);
    let mut partes = modelo.split("{}");
    saida.push_str(partes.next().unwrap_or_default());
    for (n, parte) in partes.enumerate() {
        if let Some(v) = valores.get(n) {
            let _ = write!(saida, "{v}");
        }
        saida.push_str(parte);
    }
    saida
}

/// Número já formatado com ponto, do jeito do Mac: vírgula ou ponto e, em francês, octetos.
pub fn numero(n: String) -> String {
    let i = atual();
    let n = if i.decimal == "." { n } else { n.replace('.', &i.decimal) };
    if i.codigo == "fr" { n.replace('B', "o") } else { n }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::collections::HashSet;

    /// Todos os textos entre `t!("` e `"` no código, fora os dos testes.
    fn usados() -> HashSet<String> {
        let pasta = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let mut achados = HashSet::new();
        for i in std::fs::read_dir(pasta).unwrap().flatten().filter(|i| i.path().extension().is_some_and(|e| e == "rs")) {
            let fonte = std::fs::read_to_string(i.path()).unwrap();
            let fonte = fonte.split("#[cfg(test)]").next().unwrap();
            for (onde, _) in fonte.match_indices("t!(") {
                // Fora o fim de outra macro, como format!( e assert!(.
                let sozinho = !fonte[..onde].ends_with(|c: char| c.is_alphanumeric() || c == '_');
                if let Some(resto) = fonte[onde + 3..].trim_start().strip_prefix('"').filter(|_| sozinho) {
                    achados.insert(resto.split('"').next().unwrap().to_string());
                }
            }
        }
        achados
    }

    #[test]
    fn tabela_completa() {
        let colunas = idiomas().count();
        let mut vistos = HashSet::new();
        for linha in TABELA.lines().skip(1) {
            let partes: Vec<&str> = linha.split('\t').collect();
            assert_eq!(partes.len(), colunas, "{linha}");
            assert!(vistos.insert(partes[0]), "repetido: {}", partes[0]);
            for p in &partes {
                assert!(!p.trim().is_empty(), "vazio em: {linha}");
                assert_eq!(p.matches("{}").count(), partes[0].matches("{}").count(), "{linha}");
                // Espaço no começo ou no fim muda a frase montada; tem de ser igual em todos.
                assert_eq!(p.ends_with(' '), partes[0].ends_with(' '), "{linha}");
            }
        }
    }

    #[test]
    fn todo_texto_usado_tem_traducao() {
        let tabela: HashSet<String> = TABELA.lines().skip(1).map(|l| l.split('\t').next().unwrap().to_string()).collect();
        // O próprio exemplo no comentário deste módulo.
        let usados: HashSet<String> = usados().into_iter().filter(|u| u != "…").collect();
        let faltam: Vec<_> = usados.difference(&tabela).collect();
        let sobram: Vec<_> = tabela.difference(&usados).collect();
        assert!(faltam.is_empty() && sobram.is_empty(), "sem tradução: {faltam:?}\nsem uso: {sobram:?}");
    }

    #[test]
    fn escolhe_a_coluna_e_monta() {
        let en = ler("en", ".".into());
        assert_eq!((en.codigo, en.textos["Rede"]), ("en", "Network"));
        assert_eq!(ler("ja", ".".into()).codigo, "en");
        assert_eq!(ler("de", ",".into()).textos["Fechar {}?"], "{} schließen?");
        assert_eq!(montar("{} de {}", &[&1, &"dois"]), "1 de dois");
        assert_eq!(texto("Rede"), "Rede");
    }
}
