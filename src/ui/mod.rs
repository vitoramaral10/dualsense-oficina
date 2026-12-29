//! Janela GTK. Só desenha a foto do trabalhador e manda pedidos; nenhuma leitura do controle acontece aqui.
mod acionar;
mod calibrar;
mod configurar;
mod desenho;
mod recalibrar;
mod testes;

use crate::controle::Modelo;
use crate::controle::calibracao::Fase;
use crate::controle::trabalhador::{Aviso, Foto, Ligacao, Pedido, Trabalhador};
use adw::prelude::*;
use adw::{gdk, glib, gtk};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::channel;
use std::time::Duration;

const ID: &str = "io.github.vitoramaral10.DualSenseOficina";
const REGRA: &str = include_str!("../../udev/70-dualsense.rules");

const ESTILO: &str = "
.tecla { padding: 6px 12px; border-radius: 8px; background: alpha(currentColor, .08); }
.tecla.vista { background: alpha(@success_color, .28); }
.tecla.apertada { background: @accent_bg_color; color: @accent_fg_color; }
";

pub fn rodar() -> glib::ExitCode {
    let app = adw::Application::builder().application_id(ID).build();
    let vivo: Rc<RefCell<Option<Rc<Trabalhador>>>> = Rc::default();
    app.connect_startup(|_| {
        let css = gtk::CssProvider::new();
        css.load_from_string(ESTILO);
        if let Some(tela) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&tela, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
    });
    let ao_ativar = Rc::clone(&vivo);
    app.connect_activate(move |app| {
        if let Some(janela) = app.active_window() {
            janela.present();
        } else {
            *ao_ativar.borrow_mut() = Some(abrir(app));
        }
    });
    app.connect_shutdown(move |_| {
        if let Some(t) = vivo.take() {
            t.encerrar();
        }
    });
    app.run()
}

fn abrir(app: &adw::Application) -> Rc<Trabalhador> {
    let (avisos_tx, avisos) = channel();
    let trabalhador = Rc::new(Trabalhador::iniciar(avisos_tx.clone()));

    let estreita = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        1080.0,
        adw::LengthUnit::Sp,
    ));
    let abas = adw::ViewStack::new();
    let aba = |pagina: &gtk::Widget, titulo: &str, icone: &str| abas.add_titled_with_icon(pagina, None, titulo, icone);
    let testes = testes::Pagina::nova(&trabalhador, &estreita);
    aba(testes.raiz.upcast_ref(), "Testes", "input-gaming-symbolic");
    let acionar = acionar::Pagina::nova(&trabalhador, &avisos_tx, &estreita);
    aba(acionar.raiz.upcast_ref(), "Vibração e som", "audio-speakers-symbolic");
    // Cada controle tem a sua calibração; a foto do primeiro decide quais abas aparecem.
    let calibrar = calibrar::Pagina::nova(&trabalhador, &estreita);
    let do_dualsense = [aba(calibrar.raiz.upcast_ref(), "Calibrar", "find-location-symbolic")];
    let recalibrar = recalibrar::Pagina::nova(&trabalhador, &estreita);
    let configurar = Rc::new(configurar::Pagina::nova(&trabalhador, &estreita));
    let do_8bitdo = [
        aba(recalibrar.raiz.upcast_ref(), "Calibrar", "find-location-symbolic"),
        aba(configurar.raiz.upcast_ref(), "Configurar", "emblem-system-symbolic"),
    ];

    let (espera, copiar) = tela_de_espera();
    let conteudo = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
    conteudo.add_named(&espera, Some("espera"));
    conteudo.add_named(&abas, Some("abas"));

    let situacao = gtk::Label::builder().css_classes(["dim-label", "numeric"]).build();
    let cabecalho = adw::HeaderBar::builder()
        .title_widget(&adw::ViewSwitcher::builder().stack(&abas).policy(adw::ViewSwitcherPolicy::Wide).build())
        .build();
    cabecalho.pack_end(&situacao);
    // Só os controles ligados entram na lista.
    let na_lista: Rc<RefCell<Vec<Modelo>>> = Rc::default();
    let seletor = gtk::DropDown::builder().build();
    seletor.update_property(&[gtk::accessible::Property::Label("Controle")]);
    let (dele, lista) = (Rc::clone(&trabalhador), Rc::clone(&na_lista));
    let ao_escolher = seletor.connect_selected_notify(move |s| {
        if let Some(m) = lista.borrow().get(s.selected() as usize) {
            dele.pedir(Pedido::Escolher(*m));
        }
    });
    cabecalho.pack_start(&seletor);
    let barra = adw::ToolbarView::builder().content(&conteudo).build();
    barra.add_top_bar(&cabecalho);
    let recados = adw::ToastOverlay::new();
    recados.set_child(Some(&barra));
    let janela = nova_janela(app, &recados);
    janela.add_breakpoint(estreita);
    perguntar_ao_fechar(&janela, &configurar);

    let t = Rc::clone(&trabalhador);
    let fraca = janela.downgrade();
    let mut anterior = None;
    let mut escolha = None;
    glib::timeout_add_local(Duration::from_millis(16), move || {
        if fraca.upgrade().is_none() {
            return glib::ControlFlow::Break;
        }
        for aviso in avisos.try_iter() {
            recados.add_toast(recado(aviso));
        }
        let foto = t.foto();
        if anterior.as_ref() != Some(&foto.ligacao) {
            mostrar_ligacao(&foto.ligacao, &espera, &copiar);
            conteudo.set_visible_child_name(if foto.ligacao == Ligacao::Pronto { "abas" } else { "espera" });
            anterior = Some(foto.ligacao.clone());
        }
        // Só quando muda: entre o clique e a troca, a foto ainda traz o controle antigo.
        if escolha != Some((foto.modelo, foto.ligados)) {
            let trocou = escolha.is_none_or(|(m, _)| m != foto.modelo);
            escolha = Some((foto.modelo, foto.ligados));
            // Só o clique do usuário vale como escolha.
            seletor.block_signal(&ao_escolher);
            na_lista.replace(listar_controles(&seletor, &foto));
            seletor.unblock_signal(&ao_escolher);
            for a in &do_dualsense {
                a.set_visible(foto.modelo == Modelo::DualSense);
            }
            for a in &do_8bitdo {
                a.set_visible(foto.modelo == Modelo::OitoBitDo);
            }
            if trocou {
                recalibrar.esquecer();
            }
        }
        seletor.set_sensitive(foto.fase == Fase::Livre);
        let pronto = foto.ligacao == Ligacao::Pronto;
        situacao.set_visible(pronto);
        if pronto {
            situacao.set_label(&texto_da_situacao(&foto));
            testes.atualizar(&foto);
            acionar.atualizar(&foto);
            calibrar.atualizar(&foto);
            recalibrar.atualizar(&foto);
            configurar.atualizar(&foto);
        }
        glib::ControlFlow::Continue
    });
    janela.present();
    trabalhador
}

fn listar_controles(seletor: &gtk::DropDown, foto: &Foto) -> Vec<Modelo> {
    let lista: Vec<_> = Modelo::TODOS.into_iter().zip(foto.ligados).filter(|(m, sim)| *sim || *m == foto.modelo).map(|(m, _)| m).collect();
    let nomes: Vec<_> = lista.iter().map(|m| m.nome()).collect();
    seletor.set_model(Some(&gtk::StringList::new(&nomes)));
    let posicao = lista.iter().position(|m| *m == foto.modelo).unwrap_or_default();
    seletor.set_selected(u32::try_from(posicao).unwrap_or_default());
    seletor.set_visible(lista.len() > 1);
    lista
}

/// Firmware e bateria, o que o controle informar.
fn texto_da_situacao(foto: &Foto) -> String {
    let firmware = foto.firmware.map(|v| match foto.modelo {
        Modelo::Xbox => format!("Firmware {:x}.{:02x}", v >> 8, v & 0xff),
        _ => format!("Firmware {v:04X}"),
    });
    let bateria = foto.sensores.then(|| format!("Bateria {}%", foto.entrada.bateria));
    [firmware, bateria].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn nova_janela(app: &adw::Application, recados: &adw::ToastOverlay) -> adw::ApplicationWindow {
    adw::ApplicationWindow::builder()
        .application(app)
        .title("DualSense Oficina")
        .default_width(1180)
        .default_height(720)
        .width_request(640)
        .height_request(400)
        .content(recados)
        .build()
}

/// Edição do 8BitDo que ainda não foi ao controle some com a janela.
fn perguntar_ao_fechar(janela: &adw::ApplicationWindow, configurar: &Rc<configurar::Pagina>) {
    let configurar = Rc::clone(configurar);
    janela.connect_close_request(move |janela| {
        if !configurar.mudou() {
            return glib::Propagation::Proceed;
        }
        let d = adw::AlertDialog::new(
            Some("Fechar sem gravar no controle?"),
            Some("As mudanças da aba Configurar ainda não foram gravadas e vão se perder."),
        );
        d.add_responses(&[("voltar", "Voltar"), ("fechar", "Fechar sem gravar")]);
        d.set_response_appearance("fechar", adw::ResponseAppearance::Destructive);
        d.set_close_response("voltar");
        let dela = janela.clone();
        d.connect_response(Some("fechar"), move |_, _| dela.destroy());
        d.present(Some(janela));
        glib::Propagation::Stop
    });
}

fn tela_de_espera() -> (adw::StatusPage, gtk::Button) {
    let espera = adw::StatusPage::new();
    let copiar =
        gtk::Button::builder().label("Copiar comando").halign(gtk::Align::Center).css_classes(["pill", "suggested-action"]).build();
    copiar.connect_clicked(|b| b.clipboard().set_text(&comando_da_permissao()));
    espera.set_child(Some(&copiar));
    (espera, copiar)
}

fn recado(aviso: Aviso) -> adw::Toast {
    // Erro fica até ser lido e passa à frente dos avisos que já estão na tela.
    let (texto, segundos, prioridade) = match aviso {
        Aviso::Feito(t) => (t, 4, adw::ToastPriority::Normal),
        Aviso::Erro(t) => (t, 0, adw::ToastPriority::High),
    };
    adw::Toast::builder().title(glib::markup_escape_text(&texto)).timeout(segundos).priority(prioridade).build()
}

fn mostrar_ligacao(ligacao: &Ligacao, pagina: &adw::StatusPage, copiar: &gtk::Button) {
    let (icone, titulo, texto) = match ligacao {
        Ligacao::Procurando | Ligacao::Pronto => (
            "input-gaming-symbolic",
            "Conecte o controle",
            "DualSense: use um cabo USB de dados; alguns só carregam.\n8BitDo Ultimate 2: use o cabo ou o receptor.\nXbox: use o cabo ou o Bluetooth.",
        ),
        Ligacao::SoBluetooth => (
            "bluetooth-active-symbolic",
            "Controle conectado por Bluetooth",
            "Desconecte o controle do Bluetooth e depois ligue o cabo USB. Se o cabo já estiver ligado, tire e ligue de novo.",
        ),
        Ligacao::SemPermissao => (
            "dialog-password-symbolic",
            "Falta permissão",
            "O sistema não deixa este usuário abrir o controle. Copie o comando, rode no terminal e reconecte o controle.",
        ),
    };
    pagina.set_icon_name(Some(icone));
    pagina.set_title(titulo);
    pagina.set_description(Some(texto));
    copiar.set_visible(*ligacao == Ligacao::SemPermissao);
}

/// Uma linha só, pronta para colar: grava as regras e as carrega.
fn comando_da_permissao() -> String {
    let regras = REGRA.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("' '");
    format!("printf '%s\\n' '{regras}' | sudo tee /etc/udev/rules.d/70-dualsense.rules && sudo udevadm control --reload-rules")
}

/// Duas colunas com rolagem, comuns às três páginas. Em janela estreita, `estreita` empilha uma sobre a outra.
fn colunas(estreita: &adw::Breakpoint, esquerda: &[&gtk::Widget], direita: &[&gtk::Widget]) -> gtk::ScrolledWindow {
    let grade = gtk::Box::builder().spacing(24).homogeneous(true).margin_top(24).margin_bottom(24).margin_start(24).margin_end(24).build();
    for filhos in [esquerda, direita] {
        let coluna = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(24).build();
        for f in filhos {
            coluna.append(*f);
        }
        grade.append(&coluna);
    }
    estreita.add_setter(&grade, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
    estreita.add_setter(&grade, "homogeneous", Some(&false.to_value()));
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&adw::Clamp::builder().maximum_size(1400).tightening_threshold(1200).child(&grade).build())
        .build()
}

/// Some a coluna inteira de um grupo, para a outra ocupar a largura.
fn mostrar_coluna(grupo: &adw::PreferencesGroup, sim: bool) {
    if let Some(coluna) = grupo.ancestor(gtk::Box::static_type()) {
        coluna.set_visible(sim);
    }
}

fn linha(titulo: &str, texto: &str, botoes: &[&gtk::Button]) -> adw::ActionRow {
    let l = adw::ActionRow::builder().title(titulo).subtitle(texto).build();
    for b in botoes {
        b.set_valign(gtk::Align::Center);
        l.add_suffix(*b);
    }
    l
}

/// Fração do curso como porcentagem em português.
fn porcento(v: f32) -> String {
    format!("{:.1}%", v * 100.0).replace('.', ",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn situacao_mostra_so_o_que_o_controle_informa() {
        let foto = |modelo, firmware, sensores| Foto { modelo, sensores, firmware, ..Foto::default() };
        for (f, quer) in [
            (foto(Modelo::DualSense, Some(0x0630), true), "Firmware 0630 · Bateria 0%"),
            (foto(Modelo::Xbox, Some(0x0517), false), "Firmware 5.17"),
            (foto(Modelo::Xbox, Some(0x0509), false), "Firmware 5.09"),
            (foto(Modelo::OitoBitDo, None, true), "Bateria 0%"),
            (foto(Modelo::Xbox, None, false), ""),
        ] {
            assert_eq!(texto_da_situacao(&f), quer);
        }
    }

    #[test]
    fn comando_copiado_leva_a_regra_do_arquivo_em_uma_linha() {
        let c = comando_da_permissao();
        assert!(c.starts_with("printf '%s\\n' 'KERNEL==\"hidraw*\"") && c.matches("uaccess").count() == 3 && !c.contains('\n'), "{c}");
    }
}
