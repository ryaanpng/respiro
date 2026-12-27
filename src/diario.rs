//! As últimas 24 horas, um ponto por minuto, com quem mais pesou em cada um.
//! Fica num arquivo de texto pequeno, para continuar depois de reiniciar o Mac.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::leituras::{Peso, identificar};

pub const DIA: u32 = 1440;
/// Minutos guardados na memória entre uma gravação e outra.
const LOTE: usize = 10;

/// Quem mais pesou num minuto: em memória, no processador e na bateria.
pub type Donos = [Option<(String, f32)>; 3];
pub const D_MEMORIA: usize = 0;
pub const D_CPU: usize = 1;
pub const D_WATTS: usize = 2;

pub struct Minuto {
    /// Minutos desde 1970.
    pub quando: u32,
    /// Na ordem de `Ponto::uso`.
    pub uso: [f32; 8],
    /// 0 normal, 1 alta, 2 no limite.
    pub pressao: u8,
    donos: [(u16, f32); 3],
}

#[derive(Default)]
pub struct Diario {
    pub minutos: VecDeque<Minuto>,
    /// Cada nome uma vez só; os minutos guardam a posição.
    nomes: Vec<String>,
    arquivo: Option<PathBuf>,
    por_gravar: usize,
}

pub fn minuto_atual() -> u32 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| (d.as_secs() / 60) as u32)
}

impl Diario {
    /// Lê o que foi guardado e, se o arquivo cresceu demais, reescreve só com o último dia.
    pub fn abrir(arquivo: PathBuf) -> Self {
        let mut d = Self::default();
        let texto = fs::read_to_string(&arquivo).unwrap_or_default();
        let desde = minuto_atual().saturating_sub(DIA);
        for l in texto.lines() {
            if let Some((quando, uso, pressao, donos)) = ler_linha(l)
                && quando > desde
                && d.minutos.back().is_none_or(|m| m.quando < quando)
            {
                d.por(quando, uso, pressao, donos);
            }
        }
        d.arquivo = Some(arquivo);
        if texto.lines().count() > d.minutos.len() + DIA as usize {
            d.por_gravar = d.minutos.len();
            let inteiro = d.linhas();
            if let Some(a) = &d.arquivo
                && fs::write(a, inteiro).is_ok()
            {
                d.por_gravar = 0;
            }
        }
        d
    }

    pub fn anotar(&mut self, quando: u32, uso: [f32; 8], pressao: u8, donos: Donos) {
        self.por(quando, uso, pressao, donos);
        self.por_gravar += 1;
        if self.por_gravar >= LOTE {
            self.gravar();
        }
    }

    fn por(&mut self, quando: u32, uso: [f32; 8], pressao: u8, donos: Donos) {
        let donos = donos.map(|d| d.map_or((u16::MAX, 0.0), |(nome, v)| (self.numero(nome), v)));
        self.minutos.push_back(Minuto { quando, uso, pressao, donos });
        while self.minutos.front().is_some_and(|m| m.quando + DIA <= quando) {
            self.minutos.pop_front();
        }
    }

    fn numero(&mut self, nome: String) -> u16 {
        let achado = self.nomes.iter().position(|n| *n == nome).unwrap_or_else(|| {
            self.nomes.push(nome);
            self.nomes.len() - 1
        });
        achado.min(u16::MAX as usize - 1) as u16
    }

    pub fn dono(&self, m: &Minuto, qual: usize) -> Option<(&str, f32)> {
        let (n, v) = m.donos[qual];
        self.nomes.get(n as usize).map(|nome| (nome.as_str(), v))
    }

    /// Só acrescenta o que é novo: poucas centenas de bytes a cada 10 minutos.
    pub fn gravar(&mut self) {
        let Some(arquivo) = self.arquivo.clone().filter(|_| self.por_gravar > 0) else { return };
        if let Some(p) = arquivo.parent() {
            let _ = fs::create_dir_all(p);
        }
        let texto = self.linhas();
        let aberto = fs::OpenOptions::new().create(true).append(true).open(&arquivo);
        if aberto.and_then(|mut a| a.write_all(texto.as_bytes())).is_ok() {
            self.por_gravar = 0;
        }
    }

    fn linhas(&self) -> String {
        let inicio = self.minutos.len().saturating_sub(self.por_gravar);
        let mut texto = String::new();
        for m in self.minutos.iter().skip(inicio) {
            let uso = m.uso.map(|v| if v < 1000.0 { format!("{v:.1}") } else { format!("{v:.0}") }).join(" ");
            texto += &format!("{}\t{uso}\t{}", m.quando, m.pressao);
            for q in 0..3 {
                let (nome, v) = self.dono(m, q).unwrap_or(("", 0.0));
                texto += &format!("\t{}\t{v:.1}", nome.replace(['\t', '\n'], " "));
            }
            texto.push('\n');
        }
        texto
    }
}

fn ler_linha(l: &str) -> Option<(u32, [f32; 8], u8, Donos)> {
    let c: Vec<&str> = l.split('\t').collect();
    let &[quando, uso, pressao, a, va, b, vb, e, ve] = c.as_slice() else { return None };
    let numeros: Vec<f32> = uso.split(' ').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let dono = |nome: &str, v: &str| (!nome.is_empty()).then(|| Some((nome.to_string(), v.parse().ok()?))).flatten();
    Some((quando.parse().ok()?, numeros.try_into().ok()?, pressao.parse().ok()?, [dono(a, va), dono(b, vb), dono(e, ve)]))
}

/// Soma por aplicativo e fica com o maior de cada tipo. `nucleos` é o total do Mac.
pub fn maiores(pesos: &[Peso], nucleos: usize) -> Donos {
    let mut soma: HashMap<String, [f64; 3]> = HashMap::new();
    // Descobrir o nome custa mais que medir; os miúdos não mudam quem é o maior.
    for p in pesos.iter().filter(|p| p.memoria > 15_000_000 || p.nucleos > 0.01) {
        if let Some(quem) = identificar(p.pid) {
            let s = soma.entry(quem.nome).or_default();
            s[D_MEMORIA] += p.memoria as f64;
            s[D_CPU] += 100.0 * p.nucleos / nucleos.max(1) as f64;
            s[D_WATTS] += p.watts;
        }
    }
    [0, 1, 2].map(|q| {
        let maior = soma.iter().max_by(|a, b| a.1[q].total_cmp(&b.1[q]))?;
        (maior.1[q] > 0.0).then(|| (maior.0.clone(), maior.1[q] as f32))
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn guarda_e_le_de_volta() {
        let pasta = std::env::temp_dir().join(format!("respiro-diario-{}", std::process::id()));
        let arquivo = pasta.join("dentro/historico.tsv");
        let agora = minuto_atual();
        let mut d = Diario::abrir(arquivo.clone());
        let dono = |n: &str, v| Some((n.to_string(), v));
        for i in 0..25 {
            d.anotar(agora - 25 + i, [i as f32, 2.5, 0.0, 1_234_567.0, 0.0, 0.0, 0.0, 4.2], 1, [dono("Brave Browser", 2e9), None, dono("Safari", 0.7)]);
        }
        // Dois lotes de dez foram sozinhos; o resto só na despedida.
        assert_eq!(Diario::abrir(arquivo.clone()).minutos.len(), 20);
        d.gravar();
        let e = Diario::abrir(arquivo.clone());
        assert_eq!((e.minutos.len(), e.nomes.len()), (25, 2));
        let m = &e.minutos[24];
        assert_eq!((m.uso[0], m.uso[3], m.pressao), (24.0, 1_234_567.0, 1));
        assert_eq!(e.dono(m, D_MEMORIA), Some(("Brave Browser", 2e9)));
        assert_eq!((e.dono(m, D_CPU), e.dono(m, D_WATTS)), (None, Some(("Safari", 0.7))));
        fs::remove_dir_all(pasta).unwrap();
    }

    #[test]
    fn esquece_o_que_passou_de_um_dia() {
        let mut d = Diario::default();
        for q in [100, 101, 100 + DIA, 101 + DIA] {
            d.anotar(q, [0.0; 8], 0, [None, None, None]);
        }
        assert_eq!(d.minutos.iter().map(|m| m.quando).collect::<Vec<_>>(), [100 + DIA, 101 + DIA]);
    }

    #[test]
    fn linha_estragada_nao_derruba() {
        for l in ["", "abc", "1\t2 3\t0\t\t0\t\t0\t\t0", "1\t1 2 3 4 5 6 7 x\t0\t\t0\t\t0\t\t0"] {
            assert!(ler_linha(l).is_none(), "{l}");
        }
        assert!(ler_linha("9\t1 2 3 4 5 6 7 8\t0\t\t0\t\t0\t\t0").is_some());
    }
}
