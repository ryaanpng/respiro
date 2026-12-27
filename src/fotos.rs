//! Fotos do painel para o README, com um Mac inventado: nada do Mac de quem gera aparece nelas.
//! De quebra, acusam os textos que não cabem num idioma. Só existe na versão de oficina.

use super::*;
use crate::leituras::{Cpu, Detalhes, Disco, Gpu, Grupo, Memoria, Movimento, Pressao};
use crate::sensores::Bateria;

const GB: f64 = (1u64 << 30) as f64;

/// `respiro --foto pasta`: salva todas as telas em PNG, nos temas claro e escuro, sem abrir janela.
/// Para outro idioma: `respiro --foto pasta -AppleLanguages '(fr)' -AppleLocale fr_FR`.
pub fn fotografar(pasta: &str) {
    let mtm = MainThreadMarker::new().expect("o app começa na thread principal");
    NSApplication::sharedApplication(mtm).setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let app = App::novo(mtm);
    let i = app.ivars();
    i.painel.mudar(encher);
    i.painel.animar(true);
    println!("Idioma: {}", crate::idioma::codigo());

    let janela = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            ret(0.0, 0.0, LARGURA, ALTURA),
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    janela.setContentView(Some(&i.painel));
    for (tema, nome) in unsafe { [(NSAppearanceNameDarkAqua, "escuro"), (NSAppearanceNameAqua, "claro")] } {
        let aparencia = NSAppearance::appearanceNamed(tema);
        janela.setAppearance(aparencia.as_deref());
        let salvar = |qual: &str| {
            i.painel.refazer();
            i.painel.displayIfNeeded();
            let area = i.painel.bounds();
            let Some(img) = i.painel.bitmapImageRepForCachingDisplayInRect(area) else { return };
            let botoes = i.rodape.get().unwrap();
            botoes.iter().for_each(|b| b.setAlphaValue(0.0));
            i.painel.cacheDisplayInRect_toBitmapImageRep(area, &img);
            botoes.iter().for_each(|b| b.setAlphaValue(1.0));
            aparencia.as_ref().unwrap().performAsCurrentDrawingAppearance(&block2::RcBlock::new(|| botoes_de_vidro(&img, botoes, area)));
            gravar(&img, &format!("{pasta}/{nome}-{qual}.png"));
        };
        for aba in Aba::TODAS {
            i.painel.mudar(|d| d.aba = aba);
            app.arrumar_topo();
            app.arrumar_linhas();
            app.arrumar_rodape();
            salvar(&format!("{aba:?}").to_lowercase());
        }
        i.painel.mudar(|d| d.dia = true);
        for aba in [Aba::Ram, Aba::Cpu, Aba::Disco] {
            i.painel.mudar(|d| d.aba = aba);
            app.arrumar_linhas();
            app.arrumar_rodape();
            i.painel.mirar((aba == Aba::Ram).then_some(0.76));
            salvar(&format!("dia-{aba:?}").to_lowercase());
        }
        i.painel.mirar(None);
        i.painel.mudar(|d| (d.dia, d.aba, d.tela, d.servidores.lista) = (false, Aba::Ram, Tela::Servidores, Some(servidores_de_exemplo())));
        app.arrumar();
        salvar("servidores");
        i.painel.mudar(|d| d.servidores.lista = Some(vec![]));
        app.arrumar();
        salvar("servidores-vazio");
        for (qual, comecou, agora) in [("render-ligado", true, Some("ffmpeg")), ("render-parou", true, None), ("render-espera", false, None)] {
            i.painel.mudar(|d| {
                let t = Instant::now() - std::time::Duration::from_secs(1260);
                let fechados = ["/System/Cryptexes/App/System/Applications/Safari.app", "/System/Applications/Music.app"].map(|a| (render::nome_do_caminho(a), a.to_string()));
                d.render = Some(EmRender { desde: t, comecou: comecou.then_some(t), agora: agora.map(String::from), fechados: fechados.into(), avisos: vec![], terminando: false });
                d.tela = Tela::Render;
            });
            app.arrumar();
            salvar(qual);
        }
        i.painel.mudar(|d| (d.render, d.tela) = (None, Tela::Medidores));
        for (tarefa, opcoes) in [
            (Tarefa::Ram, programas as fn() -> Vec<Opcao>),
            (Tarefa::Caches, caches),
            (Tarefa::Pastas, pastas_de_exemplo),
            (Tarefa::Render, abertos),
        ] {
            let nome = format!("{tarefa:?}").to_lowercase();
            i.painel.mudar(|d| d.alivio = Some(Alivio { opcoes: opcoes(), ..Alivio::novo(tarefa, Fase::Escolha) }));
            for (fase, qual) in [(Fase::Escolha, "lista"), (Fase::Confirmar, "confirmar")] {
                app.mudar_fase(fase);
                salvar(&format!("{nome}-{qual}"));
            }
            if tarefa != Tarefa::Render {
                let feitos = vec![("acme-store".to_string(), 1_900_000_000), ("Python".to_string(), 640_000_000)];
                i.painel.mudar(|d| d.alivio = Some(Alivio { liberado: 2_540_000_000, feitos, ..Alivio::novo(tarefa, Fase::Escolha) }));
                app.mudar_fase(Fase::Escolha);
                salvar(&format!("{nome}-pronto"));
                i.painel.mudar(|d| d.alivio = Some(Alivio::novo(tarefa, Fase::Escolha)));
                app.mudar_fase(Fase::Escolha);
                salvar(&format!("{nome}-nada"));
            }
        }
        app.sair_do_alivio();

        // A barra desenha sozinha as cores do tema; o modelo sai preto e é pintado aqui.
        let combinacoes: [(&str, &[Aba], bool); 6] = [
            ("uma", &[Aba::Ram], false),
            ("tres", &[Aba::Ram, Aba::Cpu, Aba::Disco], false),
            ("rede", &[Aba::Cpu, Aba::Rede, Aba::Bateria], false),
            ("todas", &Aba::TODAS, false),
            ("nenhuma", &[], false),
            ("alerta", &[Aba::Ram, Aba::Cpu, Aba::Bateria], true),
        ];
        for (qual, abas, aperto) in combinacoes {
            i.painel.mudar(|d| d.memoria.pressao = if aperto { Pressao::Critica } else { Pressao::Normal });
            let img = icone_da_barra(i.painel.ler(|d| d.na_barra(abas)));
            let t = img.size();
            let foto = NSImageView::initWithFrame(NSImageView::alloc(mtm), ret(0.0, 0.0, t.width, t.height));
            foto.setImage(Some(&img));
            foto.setContentTintColor(Some(&NSColor::labelColor()));
            let j = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), foto.frame(), NSWindowStyleMask::Borderless, NSBackingStoreType::Buffered, false)
            };
            unsafe { j.setReleasedWhenClosed(false) };
            j.setAppearance(aparencia.as_deref());
            j.setContentView(Some(&foto));
            if let Some(b) = foto.bitmapImageRepForCachingDisplayInRect(foto.bounds()) {
                foto.cacheDisplayInRect_toBitmapImageRep(foto.bounds(), &b);
                gravar(&b, &format!("{pasta}/{nome}-barra-{qual}.png"));
            }
        }
        i.painel.mudar(|d| d.memoria.pressao = Pressao::Normal);
    }
}

/// O vidro dos botões é feito pelo macOS na tela e não sai na foto; aqui ele é imitado.
fn botoes_de_vidro(foto: &NSBitmapImageRep, botoes: &[Retained<NSButton>; 2], area: NSRect) {
    NSGraphicsContext::saveGraphicsState_class();
    let Some(c) = NSGraphicsContext::graphicsContextWithBitmapImageRep(foto) else { return };
    NSGraphicsContext::setCurrentContext(Some(&c));
    for b in botoes.iter().filter(|b| !b.isHidden()) {
        let f = b.frame();
        let precisa = b.cell().map_or(0.0, |c| c.cellSize().width);
        if precisa > f.size.width + 0.5 {
            eprintln!("botão apertado ({precisa:.0} em {:.0}): {}", f.size.width, b.title());
        }
        let q = ret(f.origin.x, area.size.height - f.origin.y - f.size.height + 2.0, f.size.width, f.size.height - 4.0);
        let cor = b.bezelColor();
        let fundo = cor.clone().unwrap_or_else(|| NSColor::labelColor().colorWithAlphaComponent(0.11));
        fundo.setFill();
        let raio = q.size.height / 2.0;
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(q, raio, raio).fill();
        let texto = if cor.is_some() { NSColor::whiteColor() } else { NSColor::labelColor() };
        let texto = if b.isEnabled() { texto } else { texto.colorWithAlphaComponent(0.35) };
        let fonte = b.font().unwrap_or_else(|| NSFont::systemFontOfSize(13.0));
        let atributos = unsafe {
            NSDictionary::from_retained_objects(&[NSFontAttributeName, NSForegroundColorAttributeName], &[fonte.into(), texto.clone().into()])
        };
        let titulo = b.title();
        let t = unsafe { titulo.sizeWithAttributes(Some(&atributos)) };
        let icone = b.image().filter(|_| b.imagePosition() != NSCellImagePosition::NoImage);
        let li = icone.as_ref().map_or(0.0, |i| i.size().width + 5.0);
        let mut x = q.origin.x + (q.size.width - t.width - li) / 2.0;
        let meio = q.origin.y + q.size.height / 2.0;
        if let Some(i) = icone {
            let s = i.size();
            let r = ret(x, meio - s.height / 2.0, s.width, s.height);
            let cor = texto.clone();
            let pintar = block2::RcBlock::new(move |q: NSRect| {
                i.drawInRect(q);
                cor.set();
                NSRectFillUsingOperation(q, NSCompositingOperation::SourceAtop);
                objc2::runtime::Bool::YES
            });
            NSImage::imageWithSize_flipped_drawingHandler(s, false, &pintar).drawInRect(r);
            x += li;
        }
        unsafe { titulo.drawAtPoint_withAttributes(NSPoint::new(x, meio - t.height / 2.0), Some(&atributos)) };
    }
    NSGraphicsContext::restoreGraphicsState_class();
}

fn gravar(img: &NSBitmapImageRep, arquivo: &str) {
    if let Some(png) = unsafe { img.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) } {
        png.writeToFile_atomically(&NSString::from_str(arquivo), true);
    }
}

// ------------------------------------------------------------ o Mac inventado

fn encher(d: &mut Dados) {
    let gb = |v: f64| (v * GB) as u64;
    d.memoria = Memoria {
        total: gb(16.0),
        usada: gb(10.9),
        apps: gb(6.4),
        sistema: gb(2.1),
        comprimida: gb(2.4),
        cache: gb(3.8),
        livre: gb(1.3),
        swap: gb(0.8),
        trocado: 0,
        pressao: Pressao::Normal,
    };
    d.cpu = Some(Cpu { uso: 24.0, usuario: 17.0, sistema: 7.0, nucleos: vec![46.0, 38.0, 29.0, 22.0, 31.0, 14.0, 8.0, 4.0] });
    d.nucleos_eficientes = 4;
    d.gpu = Some(Gpu { uso: 17.0, render: 15.0, geometria: 9.0, memoria: gb(0.9) });
    d.disco = Disco { total: 494_384_795_648, livre: 168_300_000_000 };
    d.movimento = Movimento {
        rede: [4.2e6, 380e3],
        trafego: [18_400_000_000, 2_900_000_000],
        disco: [12.4e6, 6.1e6],
        gravado: 212_000_000_000,
        swap: 0.0,
        bateria: Some(Bateria { carga: 82.0, na_tomada: false, carregando: false, cheia: false, minutos: Some(436), ciclos: 143, graus: Some(31.0) }),
        watts: Some(7.4),
    };
    d.detalhes = Detalhes { temperatura: Some(48.0), ventoinha: None, endereco: Some("192.168.0.10".into()), ligado: 266_500 };
    d.saude = Some(96);
    let app = |nome: &str, caminho: &str, processos, memoria: f64, cpu, gpu, energia: f64, rede| Grupo {
        nome: nome.into(),
        app: (!caminho.is_empty()).then(|| caminho.into()),
        processos,
        memoria: gb(memoria),
        cpu,
        gpu,
        energia: (energia * 1e12) as u64,
        rede,
        pids: vec![],
    };
    d.grupos = vec![
        app("Safari", "/System/Cryptexes/App/System/Applications/Safari.app", 14, 2.6, 6.8, 7.5, 5.2, 3.6e6),
        app("Node.js", "", 5, 1.4, 5.1, 0.0, 3.1, 210e3),
        app("Photos", "/System/Applications/Photos.app", 3, 0.86, 2.2, 3.4, 1.4, 88e3),
        app("Music", "/System/Applications/Music.app", 2, 0.52, 1.6, 1.2, 1.1, 340e3),
        app("Mail", "/System/Applications/Mail.app", 3, 0.44, 0.7, 0.4, 0.8, 24e3),
        app("Messages", "/System/Applications/Messages.app", 2, 0.31, 0.4, 0.3, 0.5, 6e3),
        app("Notes", "/System/Applications/Notes.app", 1, 0.22, 0.2, 0.2, 0.2, 1e3),
        app(SISTEMA, "", 210, 0.3, 0.3, 2.9, 0.4, 12e3),
    ];
    (d.ritmo_pronto, d.rede_pronta) = (true, true);
    d.caches = Some(vec![
        ("Homebrew".into(), 3_900_000_000),
        ("com.apple.Safari".into(), 2_100_000_000),
        ("pip".into(), 1_300_000_000),
        ("node-gyp".into(), 640_000_000),
        ("com.apple.Music".into(), 410_000_000),
    ]);
    let agora = Instant::now();
    d.historico = (0..150u32)
        .map(|n| {
            let onda = |passo: f64, fase: f64| ((n as f64 / passo + fase).sin() + 1.0) / 2.0;
            let pico = |onde: f64, l: f64| (-((n as f64 - onde) / l).powi(2)).exp();
            let ram = 66.0 + 4.0 * onda(21.0, 0.0) + 5.0 * pico(95.0, 16.0);
            let cpu = 12.0 + 14.0 * onda(6.0, 0.4) * onda(2.3, 0.0) + 38.0 * pico(48.0, 6.0) + 22.0 * pico(112.0, 9.0);
            let gpu = 6.0 + 12.0 * onda(9.0, 1.0) + 30.0 * pico(70.0, 8.0);
            let ler = 3e6 + 9e6 * onda(5.0, 0.0) * onda(1.7, 0.0) + 5e7 * pico(60.0, 5.0);
            let grava = 2e6 + 5e6 * onda(4.0, 2.0) + 2e7 * pico(64.0, 7.0);
            let desce = 0.4e6 + 4e6 * onda(8.0, 0.0) * onda(2.0, 1.0) + 9e6 * pico(105.0, 8.0);
            let sobe = 0.1e6 + 0.7e6 * onda(5.0, 1.0);
            let quando = agora - std::time::Duration::from_millis(2000 * (149 - n) as u64);
            Ponto { quando, uso: [ram, cpu, gpu, ler, grava, desce, sobe, 4.0 + cpu / 7.0] }
        })
        .collect();
    d.diario = dia_de_exemplo();
}

fn programa(tipo: alivio::Tipo, nome: &str, detalhe: String, memoria: f64, app: Option<&str>) -> alivio::Item {
    alivio::Item { tipo, nome: nome.into(), detalhe, memoria: (memoria * GB) as u64, app: app.map(String::from), familia: vec![] }
}

fn programas() -> Vec<Opcao> {
    use alivio::Tipo::*;
    let hora = 3600;
    let v = vec![
        programa(Servidor, &t!("{}, porta {}", "Vite", 5173), alivio::tempo(5 * hora), 0.42, None),
        programa(Navegador, &t!("{}, fechar e reabrir", "Brave"), String::new(), 2.8, Some("/Applications/Brave Browser.app")),
        programa(Sessao, "Landing page", alivio::tempo(9 * hora), 0.61, None),
        programa(Sessao, "API tests", alivio::tempo(74 * hora), 0.48, None),
    ];
    v.into_iter().enumerate().map(|(n, i)| Opcao { marcada: n != 1, ..Opcao::programa(i) }).collect()
}

fn abertos() -> Vec<Opcao> {
    let v = [
        ("Brave", 2.8, "/Applications/Brave Browser.app"),
        ("Photos", 0.86, "/System/Applications/Photos.app"),
        ("Music", 0.52, "/System/Applications/Music.app"),
        ("Mail", 0.44, "/System/Applications/Mail.app"),
        ("Messages", 0.31, "/System/Applications/Messages.app"),
        ("Notes", 0.22, "/System/Applications/Notes.app"),
    ];
    let item = |(nome, m, app)| programa(alivio::Tipo::Render, nome, String::new(), m, Some(app));
    v.into_iter().enumerate().map(|(n, i)| Opcao { marcada: n < 3, ..Opcao::programa(item(i)) }).collect()
}

fn caches() -> Vec<Opcao> {
    use limpeza::{Item, Tipo::*};
    let v = vec![
        Item::exemplo(Cache, "npm", t!("pacotes de Node"), 4_700_000_000),
        Item::exemplo(Cache, "Homebrew", t!("instaladores"), 3_900_000_000),
        Item::exemplo(Cache, "Chrome", t!("páginas visitadas"), 1_800_000_000),
        Item::exemplo(Cache, "pip", t!("pacotes de Python"), 1_300_000_000),
        Item::exemplo(Cache, "Rust", t!("bibliotecas"), 920_000_000),
        Item::exemplo(EmUso, "Brave", t!("aberto"), 2_600_000_000),
        Item::exemplo(Lixeira, t!("Lixeira"), &t!("{} itens", 38), 0),
    ];
    v.into_iter().map(Opcao::cache).collect()
}

fn pastas_de_exemplo() -> Vec<Opcao> {
    use pastas::{Item, Tipo::*};
    let ha = |dias: u64| t!("há {}", alivio::tempo(dias * 86_400));
    let v = vec![
        Item::exemplo(Refaz, "acme-store", "node_modules".into(), 1_900_000_000),
        Item::exemplo(Refaz, "game-engine", "target".into(), 6_400_000_000),
        Item::exemplo(Refaz, "ml-notebooks", ".venv".into(), 3_200_000_000),
        Item::exemplo(Video, "launch-4k.mov", ha(12), 8_600_000_000),
        Item::exemplo(Video, "interview-raw.mp4", ha(41), 4_100_000_000),
        Item::exemplo(Download, "Installer.dmg", ha(64), 2_300_000_000),
        Item::exemplo(EmUso, "portfolio", "node_modules".into(), 780_000_000),
    ];
    v.into_iter().map(Opcao::pasta).enumerate().map(|(n, o)| Opcao { marcada: n < 3, ..o }).collect()
}

fn servidores_de_exemplo() -> Vec<Servidor> {
    let um = |projeto: &str, ferramenta: &str, porta, ligado, web, idade, m| Servidor {
        projeto: projeto.into(),
        ferramenta: ferramenta.into(),
        porta,
        pasta: None,
        ligado,
        web,
        idade,
        item: programa(alivio::Tipo::Servidor, projeto, String::new(), m, None),
    };
    vec![
        um("acme-store", "Next.js", 3000, true, true, 2 * 3600, 0.92),
        um("portfolio", "Vite", 5173, true, true, 26 * 3600, 0.41),
        um("api-server", "Node.js", 8080, false, true, 5 * 3600, 0.28),
        um("docs", t!("Servidor Python"), 8000, false, true, 74 * 3600, 0.06),
        um("PostgreSQL", "PostgreSQL", 5432, false, false, 74 * 3600, 0.12),
    ]
}

/// Noite dormindo, manhã leve e um aperto à tarde.
fn dia_de_exemplo() -> Diario {
    let mut d = Diario::default();
    let agora = minuto_atual();
    for n in (0..diario::DIA).filter(|n| !(500..930).contains(n)) {
        let onda = |passo: f32| ((n as f32 / passo).sin() + 1.0) / 2.0;
        let aperto = (1050..1130).contains(&n);
        let ram = if aperto { 93.0 } else { 58.0 + 20.0 * onda(90.0) };
        let cpu = if aperto { 88.0 } else { 8.0 + 30.0 * onda(23.0) * onda(7.0) };
        let uso = [ram, cpu, cpu / 2.0, 4e6 * onda(11.0), 9e6 * onda(31.0), 2e6 * onda(17.0), 3e5 * onda(5.0), 5.0 + cpu / 9.0];
        let dono = |nome: &str, v: f32| Some((nome.to_string(), v));
        let donos = [dono(if aperto { "Node.js" } else { "Safari" }, 4.1e9), dono("Safari", cpu / 2.0), dono("Music", 0.8)];
        d.anotar(agora - diario::DIA + 1 + n, uso, if aperto { 2 } else { (ram > 76.0) as u8 }, donos);
    }
    d
}
