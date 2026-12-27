// Primeiro, porque os outros usam a macro `t!` dele.
#[macro_use]
mod idioma;

mod alivio;
mod app;
mod atualizacao;
mod avisos;
mod diario;
mod inicio;
mod janela;
mod leituras;
mod limpeza;
mod painel;
mod pastas;
mod render;
mod sensores;
mod servidores;
mod simbolos;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--apenas") {
        alivio::FILTRO.set(args.get(i + 1).cloned().unwrap_or_default()).ok();
    }
    match args.get(1).map(String::as_str) {
        Some("--leituras") => imprimir_leituras(),
        Some("--simular") => simular(),
        Some("--simular-disco") => simular_disco(),
        Some("--servidores") => mostrar_servidores(),
        Some("--simular-pastas") => simular_pastas(),
        Some("--avisos") => app::testar_aviso(),
        Some("--abrir-com-o-mac") => abrir_com_o_mac(args.get(2).map(String::as_str)),
        #[cfg(feature = "oficina")]
        Some("--foto") => app::fotos::fotografar(args.get(2).map_or(".", String::as_str)),
        _ => app::rodar(),
    }
}

/// `respiro --leituras`: mostra os números no Terminal, para conferir com outras ferramentas.
fn imprimir_leituras() {
    let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
    let mut l = leituras::Leitor::novo();
    l.cpu();
    l.movimento(&l.memoria().unwrap_or_default());
    l.grupos(None);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let cpu = l.cpu();
    let inicio = std::time::Instant::now();
    let mut grupos = l.grupos(cpu.as_ref().map(|c| c.uso));
    let demora = inicio.elapsed();
    if let Some(m) = l.memoria() {
        println!(
            "RAM    {:.2} de {:.2} GB  (apps {:.2}, sistema {:.2}, comprimida {:.2}, cache {:.2}, livre {:.2})  swap {:.2}  pressão {:?}",
            gb(m.usada), gb(m.total), gb(m.apps), gb(m.sistema), gb(m.comprimida), gb(m.cache), gb(m.livre), gb(m.swap), m.pressao
        );
    }
    println!("CPU    {cpu:.1?}");
    println!("GPU    {:?}", l.gpu());
    println!("Disco  {:?}", l.disco());
    println!("Ritmo  {:.1?}", l.movimento(&l.memoria().unwrap_or_default()));
    println!("Mais   {:.1?}", l.detalhes());
    println!("Lista de processos lida em {demora:.1?}");
    let inicio = std::time::Instant::now();
    let caches: u64 = leituras::medir_caches().iter().map(|c| c.1).sum();
    println!("Caches {:.2} GB, medidos em {:.1?}", caches as f64 / 1e9, inicio.elapsed());
    grupos.sort_by_key(|g| std::cmp::Reverse(g.memoria));
    for g in grupos.iter().take(16) {
        println!("{:>8.2} GB  cpu {:>5.1}%  gpu {:>5.1}%  {:>6.1} J  {:>4} proc  {}", gb(g.memoria), g.cpu, g.gpu, g.energia as f64 / 1e9, g.processos, g.nome);
    }
}

/// `respiro --simular`: mostra o que o Aliviar RAM fecharia, sem fechar nada.
fn simular() {
    let plano = alivio::planejar(&Default::default());
    for (titulo, itens) in [("Fecha sem perguntar", plano.livres), ("Só se você escolher", plano.escolhas)] {
        println!("{titulo}: {}", painel::gb(itens.iter().map(|i| i.memoria).sum()));
        for i in itens {
            println!("  {:>8}  {:?}  {}  ({})", painel::gb(i.memoria), i.tipo, i.nome, i.detalhe);
        }
    }
}

/// `respiro --simular-disco`: mostra o que o Liberar disco apagaria, sem apagar nada.
fn simular_disco() {
    let inicio = std::time::Instant::now();
    let itens = limpeza::casa().map(|c| limpeza::planejar(&c)).unwrap_or_default();
    for i in &itens {
        println!("  {:>8}  {:?}  {}  ({})", painel::gb_disco(i.tamanho), i.tipo, i.nome, i.detalhe);
    }
    println!("medido em {:.1?}", inicio.elapsed());
}

/// `respiro --servidores`: lista quem atende em alguma porta, sem encerrar nada.
fn mostrar_servidores() {
    let inicio = std::time::Instant::now();
    for s in servidores::listar() {
        let pids: Vec<i32> = s.item.familia.iter().map(|a| a.pid).collect();
        println!("  {:>8}  porta {:<6} {}  ({}, há {}, em uso: {})  {:?}  {pids:?}", painel::gb(s.item.memoria), s.porta, s.projeto, s.ferramenta, alivio::tempo(s.idade), s.ligado, s.pasta);
    }
    println!("lido em {:.1?}", inicio.elapsed());
}

/// `respiro --simular-pastas`: mostra as pastas grandes, sem mover nada.
fn simular_pastas() {
    let inicio = std::time::Instant::now();
    let r = limpeza::casa().map(|c| pastas::procurar(&c));
    for i in r.iter().flat_map(|r| &r.itens) {
        println!("  {:>8}  {:?}  {}  ({})  {}", painel::gb_disco(i.tamanho), i.tipo, i.nome, i.detalhe, i.caminho.display());
    }
    r.iter().flat_map(|r| &r.avisos).for_each(|a| println!("  {a}"));
    println!("medido em {:.1?}", inicio.elapsed());
}

/// `respiro --abrir-com-o-mac [sim|nao]`: liga, desliga ou só mostra. Vale para a cópia instalada.
fn abrir_com_o_mac(ordem: Option<&str>) {
    if !inicio::instalado() {
        return println!("Só funciona na cópia que está em Aplicativos.");
    }
    if let Some(o) = ordem {
        if let Err(e) = inicio::definir(o == "sim") {
            println!("Não deu: {e}");
        }
    }
    println!("Abrir com o Mac: {:?}", inicio::estado());
}
