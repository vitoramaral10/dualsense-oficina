//! Página de configuração do 8BitDo: perfis, botões, curso, vibração, giro, luzes, macros e backups.
//! Tudo é editado numa cópia; só o botão Gravar leva a mudança ao controle.
use super::linha;
use crate::controle::configuracao::{self as conf, Campo, Configuracao, FUNCOES, Lugar, Macro, Passo};
use crate::controle::trabalhador::{Foto, Guardada, Lida, Pedido, Trabalhador};
use adw::prelude::*;
use adw::{gdk, glib, gtk};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Temas das luzes, com o número que o controle usa.
const TEMAS: [(u8, &str); 4] = [(2, "Dinâmico"), (3, "Roda"), (4, "Personalizado"), (5, "Apagado")];
/// Botões que ligam o giroscópio.
const BOTOES_DO_GIRO: [(u32, &str); 6] = [(0x4000, "LT"), (0x8000, "RT"), (0x400, "LB"), (0x800, "RB"), (2, "L3"), (4, "R3")];
/// Código de macro de cada botão, na ordem de `gamepad::BOTOES` sem o Home e os extras, que não viram passo.
const CODIGOS: [u16; 17] = [0x10, 0x2000, 0x1000, 0x20, 0x400, 0x800, 0x4000, 0x8000, 8, 1, 2, 4, 0, 0x200, 0x40, 0x100, 0x80];
const FIRMWARE_CONFERIDO: u16 = 110;
const LIMITE_DA_GRAVACAO: Duration = Duration::from_secs(60);
const CENTRO: [u8; 2] = [127; 2];

/// Mostra num controle da tela o valor de um perfil.
type Mostrar = Box<dyn Fn(&Configuracao, usize)>;

struct Gravacao {
    lugar: Lugar,
    inicio: Instant,
    /// Momento em que cada estado começou.
    estados: Vec<(Duration, Passo)>,
}

struct Editor {
    trabalhador: Rc<Trabalhador>,
    lida: RefCell<Option<Arc<Lida>>>,
    /// Cópia em edição.
    trabalho: RefCell<Option<Configuracao>>,
    perfil: Cell<usize>,
    /// Preenchendo a tela: os sinais dos controles não são edição.
    preenchendo: Cell<bool>,
    ocupada: Cell<bool>,
    mostrar: RefCell<Vec<Mostrar>>,
    gravacao: RefCell<Option<Gravacao>>,
    gravar: gtk::Button,
    descartar: gtk::Button,
    reler: gtk::Button,
    situacao: gtk::Label,
}

pub(super) struct Pagina {
    pub(super) raiz: gtk::Stack,
    editor: Rc<Editor>,
    aviso: adw::StatusPage,
    copiar: gtk::Button,
    tentar: gtk::Button,
    backups: adw::PreferencesGroup,
    linhas: RefCell<Vec<adw::ActionRow>>,
    pedida: Cell<Option<Instant>>,
}

impl Editor {
    /// Aplica uma edição do usuário no perfil aberto. O perfil vazio nasce aqui, com os padrões.
    fn editar(&self, mudar: impl FnOnce(&mut Configuracao, usize)) {
        if self.preenchendo.get() {
            return;
        }
        if let Some(c) = self.trabalho.borrow_mut().as_mut() {
            let p = self.perfil.get();
            c.completar(p);
            mudar(c, p);
        }
        self.preencher();
    }

    fn preencher(&self) {
        let trabalho = self.trabalho.borrow();
        let Some(c) = trabalho.as_ref() else { return };
        let p = self.perfil.get();
        // O perfil vazio aparece com os valores que teria.
        let mut visto = c.clone();
        visto.completar(p);
        self.preenchendo.set(true);
        self.mostrar.borrow().iter().for_each(|m| m(&visto, p));
        self.preenchendo.set(false);
        self.atualizar_barra();
    }

    fn mudou(&self) -> bool {
        match (self.trabalho.borrow().as_ref(), self.lida.borrow().as_ref()) {
            (Some(c), Some(l)) => !c.igual(&l.configuracao),
            _ => false,
        }
    }

    fn atualizar_barra(&self) {
        let (mudou, livre) = (self.mudou(), !self.ocupada.get() && self.gravacao.borrow().is_none());
        self.gravar.set_sensitive(mudou && livre);
        self.descartar.set_sensitive(mudou && livre);
        self.reler.set_sensitive(livre);
        let texto = if self.ocupada.get() {
            "Falando com o controle…".to_owned()
        } else if mudou {
            "Mudanças ainda não gravadas".to_owned()
        } else {
            self.lida.borrow().as_ref().map_or_else(String::new, |l| resumo(l))
        };
        self.situacao.set_label(&texto);
    }

    fn ao_mostrar(&self, m: impl Fn(&Configuracao, usize) + 'static) {
        self.mostrar.borrow_mut().push(Box::new(m));
    }

    fn chave(self: &Rc<Self>, grupo: &adw::PreferencesGroup, titulo: &str, campo: Campo) {
        let l = adw::SwitchRow::builder().title(titulo).build();
        let e = Rc::clone(self);
        l.connect_active_notify(move |l| e.editar(|c, p| c.mudar(campo, p, u32::from(l.is_active()))));
        grupo.add(&l);
        self.ao_mostrar(move |c, p| l.set_active(c.ler(campo, p) != 0));
    }

    /// `cheio` é o valor que a tela mostra como 100%; zero mostra o número puro.
    fn deslizante(self: &Rc<Self>, grupo: &adw::PreferencesGroup, titulo: &str, campo: Campo, faixa: (u32, u32), cheio: u32) {
        let (min, max) = (f64::from(faixa.0), f64::from(faixa.1));
        let escala = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, 1.0);
        escala.set_width_request(220);
        escala.set_valign(gtk::Align::Center);
        escala.set_draw_value(true);
        escala.set_value_pos(gtk::PositionType::Left);
        escala.update_property(&[gtk::accessible::Property::Label(titulo)]);
        escala.set_format_value_func(
            move |_, v| if cheio == 0 { format!("{v:.0}") } else { format!("{:.0}%", v * 100.0 / f64::from(cheio)) },
        );
        // Rolar a página com o ponteiro em cima não pode mudar o valor.
        let controladores = escala.observe_controllers();
        for c in (0..controladores.n_items()).rev().filter_map(|i| controladores.item(i)) {
            if let Ok(c) = c.downcast::<gtk::EventControllerScroll>() {
                escala.remove_controller(&c);
            }
        }
        let e = Rc::clone(self);
        escala.connect_value_changed(move |s| {
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a faixa cabe em um byte")]
            let v = s.value().round() as u32;
            e.editar(|c, p| c.mudar(campo, p, v));
        });
        let l = linha(titulo, "", &[]);
        l.add_suffix(&escala);
        grupo.add(&l);
        self.ao_mostrar(move |c, p| escala.set_value(f64::from(c.ler(campo, p))));
    }

    fn escolha(self: &Rc<Self>, grupo: &adw::PreferencesGroup, titulo: &str, campo: Campo, opcoes: &'static [(u32, &'static str)]) {
        let nomes: Vec<_> = opcoes.iter().map(|(_, n)| *n).collect();
        let l = adw::ComboRow::builder().title(titulo).model(&gtk::StringList::new(&nomes)).build();
        let e = Rc::clone(self);
        l.connect_selected_notify(move |l| {
            if let Some((v, _)) = opcoes.get(l.selected() as usize) {
                e.editar(|c, p| c.mudar(campo, p, *v));
            }
        });
        grupo.add(&l);
        self.ao_mostrar(move |c, p| {
            let v = c.ler(campo, p);
            selecionar(&l, opcoes.iter().position(|(o, _)| *o == v), opcoes.len(), "Outro");
        });
    }

    fn cor(self: &Rc<Self>, campos: Vec<Campo>, nome: &str) -> gtk::ColorDialogButton {
        let dialogo = gtk::ColorDialog::builder().with_alpha(false).title(nome).build();
        let b = gtk::ColorDialogButton::builder().dialog(&dialogo).valign(gtk::Align::Center).tooltip_text(nome).build();
        b.update_property(&[gtk::accessible::Property::Label(nome)]);
        let primeiro = campos[0];
        let e = Rc::clone(self);
        b.connect_rgba_notify(move |b| {
            let v = codigo_da_cor(&b.rgba());
            e.editar(|c, p| campos.iter().for_each(|campo| c.mudar(*campo, p, v)));
        });
        let botao = b.clone();
        self.ao_mostrar(move |c, p| botao.set_rgba(&cor_do_codigo(c.ler(primeiro, p))));
        b
    }

    /// Lista de funções de um botão. A combinação feita nos botões extras aparece como tal.
    fn funcao(self: &Rc<Self>, botao: usize) -> adw::ComboRow {
        let l = adw::ComboRow::builder().title(conf::FISICOS[botao]).model(&gtk::StringList::new(&FUNCOES.map(|(_, n)| n))).build();
        let campo = conf::funcao(botao);
        let e = Rc::clone(self);
        l.connect_selected_notify(move |l| {
            if let Some((codigo, _)) = FUNCOES.get(l.selected() as usize) {
                e.editar(|c, p| c.mudar(campo, p, *codigo));
            }
        });
        let mostrada = l.clone();
        self.ao_mostrar(move |c, p| {
            let codigo = c.ler(campo, p);
            let na_lista = FUNCOES.iter().position(|(f, _)| *f == codigo);
            selecionar(&mostrada, na_lista, FUNCOES.len(), "Combinação");
        });
        l
    }

    fn botao_extra(self: &Rc<Self>, grupo: &adw::PreferencesGroup, botao: usize) {
        let l = adw::ExpanderRow::builder().title(conf::FISICOS[botao]).build();
        let simples = self.funcao(botao);
        simples.set_title("Função");
        l.add_row(&simples);
        let fluxo = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(8)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        let campo = conf::funcao(botao);
        for (codigo, nome) in &FUNCOES[..conf::COMBINAVEIS] {
            let b = gtk::ToggleButton::with_label(nome);
            let e = Rc::clone(self);
            b.connect_toggled(move |b| {
                e.editar(|c, p| {
                    // Função que não se combina, como o turbo, dá lugar à combinação.
                    let lido = c.ler(campo, p);
                    let atual = if lido < 0x1_0000 { lido } else { 0 };
                    c.mudar(campo, p, if b.is_active() { atual | codigo } else { atual & !codigo });
                });
            });
            fluxo.insert(&b, -1);
            self.ao_mostrar(move |c, p| {
                let atual = c.ler(campo, p);
                b.set_active(atual < 0x1_0000 && atual & codigo != 0);
            });
        }
        let juntos = adw::PreferencesRow::builder().title("Apertar juntos").activatable(false).child(&fluxo).build();
        l.add_row(&juntos);
        grupo.add(&l);
        self.ao_mostrar(move |c, p| l.set_subtitle(&conf::nome_da_funcao(c.ler(campo, p))));
    }

    #[expect(clippy::many_single_char_names, reason = "letras já usadas no arquivo inteiro para as mesmas coisas")]
    fn uma_macro(self: &Rc<Self>, grupo: &adw::PreferencesGroup, i: usize) {
        let l = adw::ExpanderRow::builder().title(format!("Macro {}", i + 1)).build();
        let gravar = gtk::Button::builder().label("Gravar passos").valign(gtk::Align::Center).build();
        let apagar = gtk::Button::builder().label("Apagar").valign(gtk::Align::Center).build();
        l.add_suffix(&gravar);
        l.add_suffix(&apagar);
        let gatilhos = &FUNCOES[..conf::GATILHOS_DE_MACRO];
        let nomes: Vec<_> = gatilhos.iter().map(|(_, n)| *n).collect();
        let botao = adw::ComboRow::builder().title("Botão que dispara").model(&gtk::StringList::new(&nomes)).build();
        let sem_fim = adw::SwitchRow::builder().title("Repetir sem parar").subtitle("Até apertar o botão de novo").build();
        let vezes = adw::SpinRow::with_range(1.0, 99.0, 1.0);
        vezes.set_title("Repetições");
        let intervalo = adw::SpinRow::with_range(0.0, 10_000.0, 10.0);
        intervalo.set_title("Intervalo entre repetições (ms)");
        let passos = adw::ActionRow::builder().title("Passos").subtitle_lines(0).build();
        l.add_row(&botao);
        l.add_row(&sem_fim);
        l.add_row(&vezes);
        l.add_row(&intervalo);
        l.add_row(&passos);
        grupo.add(&l);

        let e = Rc::clone(self);
        let mudar = move |alterar: &dyn Fn(&mut Macro)| {
            e.editar(|c, p| {
                if let Some(mut m) = c.macro_em((p, i)) {
                    alterar(&mut m);
                    c.mudar_macro((p, i), m);
                }
            });
        };
        let f = mudar.clone();
        botao.connect_selected_notify(move |l| {
            if let Some((codigo, _)) = gatilhos.get(l.selected() as usize) {
                f(&|m| m.botao = *codigo);
            }
        });
        let f = mudar.clone();
        sem_fim.connect_active_notify(move |l| f(&|m| m.vezes = if l.is_active() { conf::SEM_FIM } else { 1 }));
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "limitado pela faixa do campo")]
        let numero = |l: &adw::SpinRow| l.value() as u32;
        let f = mudar.clone();
        vezes.connect_value_notify(move |l| f(&|m| m.vezes = numero(l)));
        intervalo.connect_value_notify(move |l| mudar(&|m| m.intervalo = numero(l)));
        let e = Rc::clone(self);
        gravar.connect_clicked(move |_| e.alternar_gravacao(i));
        let e = Rc::clone(self);
        apagar.connect_clicked(move |_| e.editar(|c, p| c.apagar_macro((p, i))));

        let e = Rc::downgrade(self);
        self.ao_mostrar(move |c, p| {
            let m = c.macro_em((p, i));
            let gravando = e.upgrade().and_then(|e| e.gravacao.borrow().as_ref().map(|g| g.lugar));
            gravar.set_label(if gravando == Some((p, i)) { "Parar" } else { "Gravar passos" });
            gravar.set_sensitive(gravando.is_none_or(|l| l == (p, i)));
            apagar.set_sensitive(m.is_some() && gravando.is_none());
            for campo in [botao.upcast_ref::<gtk::Widget>(), sem_fim.upcast_ref(), vezes.upcast_ref(), intervalo.upcast_ref()] {
                campo.set_visible(m.is_some());
            }
            let Some(m) = m else {
                l.set_subtitle(if gravando == Some((p, i)) { "Gravando: use o controle" } else { "Vazia" });
                passos.set_subtitle("Clique em Gravar passos, aperte a sequência no controle e clique em Parar.");
                return;
            };
            let feitos = c.passos((p, i));
            l.set_subtitle(&format!("{} dispara {} passos", conf::nome_da_funcao(m.botao), feitos.len()));
            selecionar(&botao, gatilhos.iter().position(|(c, _)| *c == m.botao), gatilhos.len(), "Outro");
            sem_fim.set_active(m.vezes == conf::SEM_FIM);
            vezes.set_sensitive(m.vezes != conf::SEM_FIM);
            vezes.set_value(if m.vezes == conf::SEM_FIM { 1.0 } else { f64::from(m.vezes) });
            intervalo.set_value(f64::from(m.intervalo));
            passos.set_subtitle(&feitos.iter().copied().map(texto_do_passo).collect::<Vec<_>>().join(" → "));
        });
    }

    fn alternar_gravacao(&self, i: usize) {
        let anterior = self.gravacao.take();
        if let Some(g) = anterior {
            self.concluir_gravacao(&g);
        } else {
            *self.gravacao.borrow_mut() = Some(Gravacao { lugar: (self.perfil.get(), i), inicio: Instant::now(), estados: vec![] });
        }
        self.preencher();
    }

    fn concluir_gravacao(&self, g: &Gravacao) {
        let passos = passos_da_gravacao(&g.estados);
        if passos.is_empty() {
            return;
        }
        self.editar(|c, _| {
            let livre = || {
                // PR, PL, L4 e R4 primeiro: não têm outra função de fábrica.
                let usados: Vec<_> = (0..conf::MACROS).filter_map(|j| c.macro_em((g.lugar.0, j))).map(|m| m.botao).collect();
                FUNCOES[16..20].iter().chain(&FUNCOES[..16]).map(|(b, _)| *b).find(|b| !usados.contains(b)).unwrap_or_default()
            };
            let m = c.macro_em(g.lugar).unwrap_or_else(|| Macro { botao: livre(), vezes: 1, intervalo: 100 });
            // O cabeçalho vem antes: o de uma macro nova é zerado, e os passos entram nele depois.
            c.mudar_macro(g.lugar, m);
            c.trocar_passos(g.lugar, &passos);
        });
    }

    /// shortcut: amostra a 60 Hz, a cadência da tela; ler na thread do controle se aparecer toque mais curto que isso.
    fn acompanhar_gravacao(&self, foto: &Foto) {
        let acabou = {
            let mut gravacao = self.gravacao.borrow_mut();
            let Some(g) = gravacao.as_mut() else { return };
            let estado = Passo {
                ms: 0,
                botoes: CODIGOS.iter().enumerate().fold(0, |a, (i, c)| if foto.entrada.botoes >> i & 1 == 1 { a | c } else { a }),
                esquerdo: foto.entrada.esquerdo.map(degrau),
                direito: foto.entrada.direito.map(degrau),
            };
            let agora = g.inicio.elapsed();
            if g.estados.last().is_none_or(|(_, e)| *e != estado) {
                g.estados.push((agora, estado));
            }
            g.estados.len() > conf::MAX_PASSOS || agora >= LIMITE_DA_GRAVACAO
        };
        if acabou {
            self.alternar_gravacao(0);
        }
    }
}

/// O controle mandou `estados`; cada passo dura até o seguinte. O silêncio do começo e do fim não conta.
fn passos_da_gravacao(estados: &[(Duration, Passo)]) -> Vec<Passo> {
    let solto = |p: &Passo| p.botoes == 0 && p.esquerdo == CENTRO && p.direito == CENTRO;
    let passos = estados.windows(2).map(|par| {
        let ms = par[1].0.saturating_sub(par[0].0).as_millis();
        Passo { ms: u16::try_from(ms).unwrap_or(u16::MAX).max(1), ..par[0].1 }
    });
    let mut passos: Vec<_> = passos.skip_while(solto).take(conf::MAX_PASSOS).collect();
    while passos.last().is_some_and(solto) {
        passos.pop();
    }
    if !passos.is_empty() {
        // Termina solto: não se sabe se o controle larga sozinho o que o último passo segurava.
        passos.truncate(conf::MAX_PASSOS - 1);
        passos.push(Passo { ms: 20, botoes: 0, esquerdo: CENTRO, direito: CENTRO });
    }
    passos
}

/// Só cinco posições por eixo: a mão treme, e cada tremida gastaria um dos 200 passos.
fn degrau(v: f32) -> u8 {
    match v {
        v if v < -0.75 => 0,
        v if v < -0.35 => 64,
        v if v > 0.75 => 255,
        v if v > 0.35 => 191,
        _ => 127,
    }
}

fn texto_do_passo(p: Passo) -> String {
    let mut partes = Vec::new();
    if p.botoes != 0 {
        partes.push(conf::nome_da_funcao(u32::from(p.botoes)));
    }
    for (nome, v) in [("esquerdo", p.esquerdo), ("direito", p.direito)] {
        if v != CENTRO {
            let lado = |v: u8, menos, mais| match v.cmp(&127) {
                Ordering::Less => menos,
                Ordering::Greater => mais,
                Ordering::Equal => "",
            };
            partes.push(format!("analógico {nome} {}{}", lado(v[1], "↑", "↓"), lado(v[0], "←", "→")));
        }
    }
    let o_que = if partes.is_empty() { "pausa".to_owned() } else { partes.join(" + ") };
    format!("{o_que} ({} ms)", p.ms)
}

/// Marca a opção; valor que não está entre as `quantas` aparece como `outro`, porque a lista não aceita ficar sem seleção.
fn selecionar(l: &adw::ComboRow, em: Option<usize>, quantas: usize, outro: &str) {
    if em.is_none()
        && let Some(lista) = l.model().and_downcast::<gtk::StringList>()
        && lista.n_items() as usize == quantas
    {
        lista.append(outro);
    }
    l.set_selected(u32::try_from(em.unwrap_or(quantas)).unwrap_or_default());
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "canal entre 0 e 1")]
fn codigo_da_cor(c: &gdk::RGBA) -> u32 {
    let canal = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    canal(c.red()) << 16 | canal(c.green()) << 8 | canal(c.blue())
}

fn cor_do_codigo(v: u32) -> gdk::RGBA {
    let [_, r, g, b] = v.to_be_bytes().map(|c| f32::from(c) / 255.0);
    gdk::RGBA::new(r, g, b, 1.0)
}

fn resumo(l: &Lida) -> String {
    let perfil = l.configuracao.ativo().map_or_else(|| "padrão de fábrica em uso".into(), |p| format!("perfil {} em uso", p + 1));
    let Some(e) = l.estado else { return format!("Lida do controle: {perfil}") };
    let bateria = e.bateria.map_or_else(String::new, |b| format!(", bateria {b}%"));
    let versao = |v: u16| format!("{},{:02}", v / 100, v % 100);
    let aviso = if e.firmware == FIRMWARE_CONFERIDO {
        String::new()
    } else {
        format!(". ⚠ Formato conferido só no firmware {}", versao(FIRMWARE_CONFERIDO))
    };
    format!("Firmware {}{bateria}, {perfil}{aviso}", versao(e.firmware))
}

fn grupo(titulo: &str, texto: &str) -> adw::PreferencesGroup {
    let g = adw::PreferencesGroup::builder().title(titulo).build();
    if !texto.is_empty() {
        g.set_description(Some(texto));
    }
    g
}

fn secao_do_perfil(e: &Rc<Editor>) -> [adw::PreferencesGroup; 1] {
    let g = grupo("Perfil", "O botão de perfil do controle alterna entre os três e o padrão de fábrica.");
    let ligado = adw::SwitchRow::builder().title("Usar este perfil").build();
    let nome = adw::EntryRow::builder().title("Nome").max_length(16).build();
    let padrao = gtk::Button::with_label("Restaurar");
    g.add(&ligado);
    g.add(&nome);
    g.add(&linha("Voltar tudo ao padrão", "Botões, curso, luzes e macros deste perfil", &[&padrao]));
    let dele = Rc::clone(e);
    ligado.connect_active_notify(move |l| {
        let sim = l.is_active();
        // `editar` já cria o perfil que estava vazio.
        dele.editar(|c, p| {
            if !sim {
                c.desligar(p);
            }
        });
    });
    let dele = Rc::clone(e);
    nome.connect_changed(move |n| dele.editar(|c, p| c.renomear(p, &n.text())));
    let dele = Rc::clone(e);
    padrao.connect_clicked(move |_| {
        dele.editar(|c, p| {
            let nome = c.nome(p);
            c.restaurar_padrao(p, &nome);
        });
    });
    let dele = Rc::downgrade(e);
    e.ao_mostrar(move |c, p| {
        let vale = dele.upgrade().and_then(|e| e.trabalho.borrow().as_ref().map(|t| t.ligado(p)));
        ligado.set_active(vale == Some(true));
        // Reescrever o mesmo texto jogaria o cursor para o começo.
        if nome.text() != c.nome(p) {
            nome.set_text(&c.nome(p));
        }
    });
    [g]
}

fn secao_do_curso(e: &Rc<Editor>, campos: [[Campo; 2]; 2], nomes: [&str; 2], faixas: [(u32, u32); 2]) -> [adw::PreferencesGroup; 2] {
    let mut lados = campos.into_iter().zip(nomes).map(|([inicio, fim], nome)| {
        let g = grupo(nome, "");
        e.deslizante(&g, "Zona morta", inicio, faixas[0], faixas[1].1);
        e.deslizante(&g, "Curso até 100%", fim, faixas[1], faixas[1].1);
        g
    });
    [(); 2].map(|()| lados.next().expect("são dois lados"))
}

fn secao_das_luzes(e: &Rc<Editor>) -> ([adw::PreferencesGroup; 1], [adw::PreferencesGroup; 2]) {
    let g = grupo("Tema", "Muda na hora, sem precisar gravar, e vale para todos os perfis.");
    let nomes = TEMAS.map(|(_, n)| n);
    let tema = adw::ComboRow::builder().title("Tema em uso").model(&gtk::StringList::new(&nomes)).build();
    let dele = Rc::clone(e);
    tema.connect_selected_notify(move |l| {
        if !dele.preenchendo.get()
            && let Some((t, _)) = TEMAS.get(l.selected() as usize)
        {
            dele.trabalhador.pedir(Pedido::Tema(*t));
        }
    });
    let dele = Rc::downgrade(e);
    g.add(&tema);
    e.ao_mostrar(move |_, _| {
        let atual = dele.upgrade().and_then(|e| e.lida.borrow().as_ref().and_then(|l| l.tema));
        selecionar(&tema, TEMAS.iter().position(|(t, _)| Some(*t) == atual), TEMAS.len(), "Outro");
    });

    let cores = grupo("Cores deste perfil", "Só aparecem com o tema correspondente em uso.");
    for (titulo, campos) in [("Dinâmico", conf::COR_DINAMICA), ("Roda", conf::COR_DA_RODA)] {
        let l = linha(titulo, "Cor e fundo", &[]);
        for (campo, nome) in campos.into_iter().zip(["cor", "fundo"]) {
            l.add_suffix(&e.cor(vec![campo], &format!("{titulo}: {nome}")));
        }
        cores.add(&l);
    }
    e.deslizante(&cores, "Velocidade da roda", conf::VELOCIDADE_DA_RODA, (1, 15), 0);

    let luzes = grupo("Personalizado", "Uma cor para cada luz.");
    let todas = linha("Todas de uma vez", "", &[]);
    todas.add_suffix(&e.cor((0..conf::LUZES).map(conf::cor_da_luz).collect(), "Todas as luzes"));
    luzes.add(&todas);
    let fluxo = gtk::FlowBox::builder().selection_mode(gtk::SelectionMode::None).max_children_per_line(8).margin_top(12).build();
    for i in 0..conf::LUZES {
        fluxo.insert(&e.cor(vec![conf::cor_da_luz(i)], &format!("Luz {}", i + 1)), -1);
    }
    luzes.add(&fluxo);
    ([g], [cores, luzes])
}

/// Escolha do perfil, situação e os botões que falam com o controle.
fn barra(e: &Rc<Editor>) -> gtk::Box {
    let perfil = gtk::DropDown::from_strings(&["Perfil 1", "Perfil 2", "Perfil 3"]);
    perfil.update_property(&[gtk::accessible::Property::Label("Perfil a editar")]);
    let dele = Rc::clone(e);
    perfil.connect_selected_notify(move |d| {
        // A gravação de macro em curso é do perfil anterior.
        dele.gravacao.take();
        dele.perfil.set((d.selected() as usize).min(conf::PERFIS - 1));
        dele.preencher();
    });
    let dele = Rc::clone(e);
    e.gravar.connect_clicked(move |_| {
        if let Some(c) = dele.trabalho.borrow().as_ref() {
            dele.trabalhador.pedir(Pedido::GravarConfiguracao(Box::new(c.clone())));
        }
    });
    let dele = Rc::clone(e);
    e.descartar.connect_clicked(move |_| {
        let lida = dele.lida.borrow().as_ref().map(|l| l.configuracao.clone());
        *dele.trabalho.borrow_mut() = lida;
        dele.preencher();
    });
    let dele = Rc::clone(e);
    e.reler.connect_clicked(move |_| dele.trabalhador.pedir(Pedido::LerConfiguracao));

    let barra = gtk::Box::builder().spacing(12).margin_top(12).margin_start(24).margin_end(24).build();
    barra.append(&perfil);
    barra.append(&e.situacao);
    barra.append(&e.reler);
    barra.append(&e.descartar);
    barra.append(&e.gravar);
    barra
}

impl Pagina {
    pub(super) fn nova(t: &Rc<Trabalhador>, estreita: &adw::Breakpoint) -> Self {
        let editor = Rc::new(Editor {
            trabalhador: Rc::clone(t),
            lida: RefCell::default(),
            trabalho: RefCell::default(),
            perfil: Cell::new(0),
            preenchendo: Cell::new(false),
            ocupada: Cell::new(false),
            mostrar: RefCell::default(),
            gravacao: RefCell::default(),
            gravar: gtk::Button::builder().label("Gravar no controle").css_classes(["suggested-action"]).build(),
            descartar: gtk::Button::with_label("Descartar"),
            reler: gtk::Button::builder().icon_name("view-refresh-symbolic").tooltip_text("Ler do controle de novo").build(),
            situacao: gtk::Label::builder().css_classes(["dim-label"]).wrap(true).xalign(0.0).hexpand(true).build(),
        });
        let e = &editor;

        let secoes = gtk::Stack::builder().hexpand(true).build();
        let por = |nome: &str, esquerda: &[adw::PreferencesGroup], direita: &[adw::PreferencesGroup]| {
            let [esquerda, direita] = [esquerda, direita].map(|l| l.iter().map(Cast::upcast_ref).collect::<Vec<&gtk::Widget>>());
            secoes.add_titled(&super::colunas(estreita, &esquerda, &direita), Some(nome), nome);
        };
        let backups = grupo("Backups", "Um é salvo antes de cada gravação. Carregar só preenche a tela: depois confira e grave.");
        por("Perfil", &secao_do_perfil(e), std::slice::from_ref(&backups));

        let extras = grupo("Botões extras", "No X-input eles não têm código próprio: fazem a função escolhida aqui.");
        (conf::PRIMEIRO_EXTRA..conf::FISICOS.len()).for_each(|b| e.botao_extra(&extras, b));
        let todos = grupo("Todos os outros", "");
        let padrao = gtk::Button::builder().label("Voltar ao padrão").valign(gtk::Align::Center).build();
        let dele = Rc::clone(e);
        padrao.connect_clicked(move |_| dele.editar(Configuracao::restaurar_botoes));
        extras.set_header_suffix(Some(&padrao));
        (0..conf::PRIMEIRO_EXTRA).for_each(|b| todos.add(&e.funcao(b)));
        por("Botões", &[extras], &[todos]);

        let lados = ["Analógico esquerdo", "Analógico direito"];
        let [esquerdo, direito] = secao_do_curso(e, conf::ANALOGICOS, lados, [(0, 64), (68, 128)]);
        let opcoes = grupo("Trocas", "");
        e.chave(&opcoes, "Trocar esquerdo e direito", conf::TROCAR_ANALOGICOS);
        e.chave(&opcoes, "Trocar o esquerdo com o direcional", conf::TROCAR_DIRECIONAL);
        for ((g, [x, y]), nome) in [(&esquerdo, [0, 1]), (&direito, [2, 3])].into_iter().zip(["esquerdo", "direito"]) {
            e.chave(g, &format!("Inverter o {nome} na horizontal"), conf::INVERTER[x]);
            e.chave(g, &format!("Inverter o {nome} na vertical"), conf::INVERTER[y]);
        }
        por("Analógicos", &[esquerdo, opcoes], &[direito]);

        let [lt, rt] = secao_do_curso(e, conf::GATILHOS, ["Gatilho LT", "Gatilho RT"], [(0, 120), (130, 255)]);
        e.chave(&lt, "Trocar LT e RT", conf::TROCAR_GATILHOS);
        por("Gatilhos", &[lt], &[rt]);

        let motores = grupo("Força da vibração", "");
        for (campo, nome) in conf::MOTORES.into_iter().zip(["Motor esquerdo", "Motor direito"]) {
            e.deslizante(&motores, nome, campo, (0, 5), 5);
        }
        let nos_gatilhos = grupo("Vibração nos gatilhos", "");
        e.chave(&nos_gatilhos, "Ligada", conf::GATILHOS_VIBRAM);
        for ([inicio, fim], nome) in conf::VIBRACAO_DOS_GATILHOS.into_iter().zip(["LT", "RT"]) {
            e.deslizante(&nos_gatilhos, &format!("{nome}: mínimo"), inicio, (1, 45), 100);
            e.deslizante(&nos_gatilhos, &format!("{nome}: máximo"), fim, (55, 100), 100);
        }
        por("Vibração", &[motores], &[nos_gatilhos]);

        let giro = grupo("Giroscópio", "Move um analógico inclinando o controle.");
        e.escolha(&giro, "Move", conf::GIRO, &[(0, "Nada: desligado"), (1, "Analógico direito"), (2, "Analógico esquerdo")]);
        e.escolha(&giro, "Botão que ativa", conf::GIRO_BOTAO, &BOTOES_DO_GIRO);
        e.escolha(&giro, "Como ativa", conf::GIRO_ACIONAMENTO, &[(1, "Enquanto segura"), (2, "Aperta para ligar e desligar")]);
        let ajuste = grupo("Resposta", "");
        e.deslizante(&ajuste, "Sensibilidade", conf::GIRO_SENSIBILIDADE, (1, 10), 0);
        e.deslizante(&ajuste, "Compensação da zona morta", conf::GIRO_COMPENSACAO, (0, 100), 100);
        por("Giroscópio", &[giro], &[ajuste]);

        let (tema, cores) = secao_das_luzes(e);
        let [cores, luzes] = cores;
        let [tema] = tema;
        por("Luzes", &[tema, cores], &[luzes]);

        let macros = grupo("Macros", "Até quatro por perfil, com 200 passos cada. Home e os botões extras não viram passo.");
        (0..conf::MACROS).for_each(|i| e.uma_macro(&macros, i));
        por("Macros", &[macros], &[]);

        let corpo = gtk::Box::builder().vexpand(true).build();
        corpo.append(&gtk::StackSidebar::builder().stack(&secoes).width_request(150).build());
        corpo.append(&secoes);
        let pronta = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).build();
        pronta.append(&barra(e));
        pronta.append(&corpo);

        let botao = |rotulo: &str| gtk::Button::builder().label(rotulo).halign(gtk::Align::Center).css_classes(["pill"]).build();
        let (copiar, tentar) = (botao("Copiar comando"), botao("Tentar de novo"));
        copiar.connect_clicked(|b| b.clipboard().set_text(&super::comando_da_permissao()));
        let dele = Rc::clone(t);
        tentar.connect_clicked(move |_| dele.pedir(Pedido::LerConfiguracao));
        let botoes = gtk::Box::builder().spacing(12).halign(gtk::Align::Center).build();
        botoes.append(&copiar);
        botoes.append(&tentar);
        let aviso = adw::StatusPage::builder().child(&botoes).build();
        let raiz = gtk::Stack::new();
        raiz.add_named(&aviso, Some("aviso"));
        raiz.add_named(&pronta, Some("pronta"));
        Self { raiz, editor, aviso, copiar, tentar, backups, linhas: RefCell::default(), pedida: Cell::default() }
    }

    pub(super) fn mudou(&self) -> bool {
        self.editor.mudou()
    }

    pub(super) fn atualizar(&self, foto: &Foto) {
        if !self.raiz.is_mapped() {
            return;
        }
        // O D-input manda os extras; só o X-input configura.
        if foto.botoes.contains(&"L4") {
            self.avisar(
                "input-gaming-symbolic",
                "Ligue o controle no modo X-input",
                "A configuração só funciona nele. Desligue o controle e ligue só com o Home, sem segurar B.",
                [false, false],
            );
            return;
        }
        let e = &self.editor;
        let ocupada = matches!(foto.guardada, Guardada::Ocupada);
        if e.ocupada.replace(ocupada) != ocupada {
            e.atualizar_barra();
        }
        match &foto.guardada {
            Guardada::NaoLida => {
                // A foto demora a refletir o pedido; sem a espera sairia um por quadro.
                if self.pedida.get().is_none_or(|q| q.elapsed() > Duration::from_secs(2)) {
                    self.pedida.set(Some(Instant::now()));
                    e.trabalhador.pedir(Pedido::LerConfiguracao);
                }
            }
            Guardada::Ocupada => {
                if e.lida.borrow().is_none() {
                    self.avisar("emblem-synchronizing-symbolic", "Lendo a configuração", "Leva alguns segundos.", [false, false]);
                }
            }
            Guardada::SemPermissao => self.avisar(
                "dialog-password-symbolic",
                "Falta permissão para configurar",
                "Copie o comando, rode no terminal e reconecte o controle ou o receptor.",
                [true, true],
            ),
            Guardada::Falhou(erro) => {
                self.avisar("dialog-warning-symbolic", "Não consegui ler a configuração", erro, [false, true]);
            }
            Guardada::Lida(lida) => {
                let nova = e.lida.borrow().as_ref().is_none_or(|l| !Arc::ptr_eq(l, lida));
                if nova {
                    self.receber(lida);
                }
                self.raiz.set_visible_child_name("pronta");
                e.acompanhar_gravacao(foto);
            }
        }
    }

    /// Edição pendente sobrevive a uma releitura ou a uma gravação que falhou.
    fn receber(&self, lida: &Arc<Lida>) {
        let e = &self.editor;
        let trabalho = match (e.trabalho.take(), e.lida.borrow().as_ref()) {
            (Some(minha), Some(base)) => minha.reaplicar(&base.configuracao, &lida.configuracao),
            _ => lida.configuracao.clone(),
        };
        *e.trabalho.borrow_mut() = Some(trabalho);
        *e.lida.borrow_mut() = Some(Arc::clone(lida));
        let mut linhas = self.linhas.borrow_mut();
        for l in linhas.drain(..) {
            self.backups.remove(&l);
        }
        for (quando, c) in &lida.backups {
            let carregar = gtk::Button::with_label("Carregar");
            let (dele, c) = (Rc::clone(e), c.clone());
            carregar.connect_clicked(move |_| {
                *dele.trabalho.borrow_mut() = Some(c.clone());
                dele.preencher();
            });
            let l = linha(&super::calibrar::data(*quando), "", &[&carregar]);
            self.backups.add(&l);
            linhas.push(l);
        }
        self.backups.set_visible(!linhas.is_empty());
        e.preencher();
    }

    fn avisar(&self, icone: &str, titulo: &str, texto: &str, [copiar, tentar]: [bool; 2]) {
        self.aviso.set_icon_name(Some(icone));
        self.aviso.set_title(titulo);
        self.aviso.set_description(Some(&glib::markup_escape_text(texto)));
        self.copiar.set_visible(copiar);
        self.tentar.set_visible(tentar);
        self.raiz.set_visible_child_name("aviso");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controle::gamepad::BOTOES;

    #[test]
    fn codigo_de_cada_botao_da_macro_bate_com_o_nome() {
        for (nome, codigo) in BOTOES.iter().zip(CODIGOS).filter(|(n, _)| **n != "Home") {
            assert_eq!(conf::nome_da_funcao(u32::from(codigo)), *nome);
        }
    }

    #[test]
    fn gravacao_vira_passos_sem_o_silencio_das_pontas() {
        let estado = |ms, botoes| (Duration::from_millis(ms), Passo { ms: 0, botoes, esquerdo: CENTRO, direito: CENTRO });
        let obtido = passos_da_gravacao(&[estado(0, 0), estado(900, 0x2000), estado(980, 0), estado(1100, 0x10), estado(1150, 0)]);
        assert_eq!(obtido.iter().map(|p| (p.ms, p.botoes)).collect::<Vec<_>>(), [(80, 0x2000), (120, 0), (50, 0x10), (20, 0)]);
        assert_eq!(passos_da_gravacao(&[estado(0, 0)]), []);
    }

    #[test]
    fn cor_vai_e_volta() {
        for v in [0, 0xff_ffff, 0x26_0032, 0xcc_6200] {
            assert_eq!(codigo_da_cor(&cor_do_codigo(v)), v);
        }
    }
}
