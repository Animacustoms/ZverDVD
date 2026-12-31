//! The rows of the menu: what each sets, its words, and the values offered.

/// The menu's pages, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Screen,
    Effects,
    Controls,
    /// Last: a title whose camera code is not known has no such page.
    Camera,
}

pub(super) const PAGES: [Page; 4] = [Page::Screen, Page::Effects, Page::Controls, Page::Camera];

/// The rows' variables that change how the title's programs are translated (`victory_shader::emit::Options::postfx`). All four are
/// on unless `0`. tools/macos/forjavi-play.sh has the same four, by their keys (`ahead_effects`; a test compares them).
pub(super) const IN_PROGRAMS: [&str; 4] = ["VICTORY_POSTFX_DOF", "VICTORY_POSTFX_VIGNETTE", "VICTORY_POSTFX_DARK_EDGES", "VICTORY_POSTFX_HEAT_HAZE"];

/// The menu's languages; everything has its words in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lang {
    En,
    Ru,
    Uk,
    /// Brazil's.
    Pt,
}

pub(super) type Words = [&'static str; 4];

/// What takes a row's value while the title runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Counter,
    FrameGeneration,
    HdrWhite,
    HdrShadows,
    SkyOpen,
    SkyCap,
    MouseSpeed,
    FirstPerson,
    FirstPersonAngle,
    /// Nothing: the switch is read once, at the start.
    Start,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Kind {
    /// 0 or 1; the words for off and on.
    Switch { off: Words, on: Words },
    /// One of the values, of the unit; the words a value of 0 has, if of its own.
    Bar { values: &'static [f64], unit: Words, zero: Option<Words> },
}

/// How the row's variable is written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Form {
    /// `1`; `0` or unset is off.
    One,
    /// On unless it is `0`.
    UnlessZero,
    /// `mvfg`, or another generator that was asked for; `0` or unset is off.
    Generator,
    /// A number; what it is without the variable.
    Number(f64),
    /// The first of several numbers; the others are kept. 0 without the variable.
    First,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Row {
    /// The key in the file.
    pub key: &'static str,
    pub page: Page,
    pub name: Words,
    /// Up to two lines, 78 letters each at most.
    pub about: [Words; 2],
    pub kind: Kind,
    pub target: Target,
    pub variable: &'static str,
    pub form: Form,
    /// Its effect is to be seen in the picture: the panel gets out of the way.
    pub small: bool,
    /// Does something with HDR on alone.
    pub hdr: bool,
}

/// (Portuguese says "on" by the gender and number of what is on.)
const fn off_on(off: &'static str, on: &'static str) -> Kind {
    Kind::Switch { off: ["off", "выкл.", "вимк.", off], on: ["on", "вкл.", "увімк.", on] }
}
const OFF_ON: Kind = off_on("desligado", "ligado");
const OFF_ON_A: Kind = off_on("desligada", "ligada");
const OFF_ON_AS: Kind = off_on("desligadas", "ligadas");
const NONE: Words = [""; 4];

const fn effect(key: &'static str, variable: &'static str, kind: Kind, name: Words, about: [Words; 2]) -> Row {
    Row { key, page: Page::Effects, name, about, kind, target: Target::Start, variable, form: Form::UnlessZero, small: false, hdr: false }
}

pub(super) const HDR: usize = 2;

pub(super) const ROWS: [Row; 15] = [
    Row {
        key: "frame_counter",
        page: Page::Screen,
        name: ["Frame-rate counter", "Счётчик кадров", "Лічильник кадрів", "Contador de FPS"],
        about: [["How many frames a second the game makes, in the corner.", "Сколько кадров в секунду делает игра, в углу экрана.", "Скільки кадрів за секунду видає гра, у кутку екрана.", "Quantos quadros por segundo o jogo faz, no canto da tela."], ["Without the menu: fn+F9.", "Без меню: fn+F9.", "Без меню: fn+F9.", "Sem abrir o menu: fn+F9."]],
        kind: OFF_ON,
        target: Target::Counter,
        variable: "VICTORY_METAL_FPS_OVERLAY",
        form: Form::UnlessZero,
        small: false,
        hdr: false,
    },
    Row {
        key: "frame_generation",
        page: Page::Screen,
        name: ["Frame generation", "Генерация кадров", "Генерація кадрів", "Geração de quadros"],
        about: [["One more picture between every two of the game's.", "Ещё одна картинка между каждыми двумя кадрами игры.", "Ще одне зображення між кожними двома кадрами гри.", "Uma imagem a mais entre cada dois quadros do jogo."], ["Motion looks smoother; the game itself does not get faster.", "Движение плавнее, но сама игра быстрее не становится.", "Рух плавніший, але сама гра швидшою не стає.", "O movimento fica mais suave, mas o jogo em si não fica mais rápido."]],
        kind: OFF_ON_A,
        target: Target::FrameGeneration,
        variable: "VICTORY_FRAMEGEN",
        form: Form::Generator,
        small: false,
        hdr: false,
    },
    Row {
        key: "hdr",
        page: Page::Screen,
        name: ["HDR", "HDR", "HDR", "HDR"],
        about: [["Brighter lights and more detail in them.", "Ярче огни и солнце, и в них видно больше деталей.", "Яскравіші вогні та сонце, і в них видно більше деталей.", "Luzes mais fortes e com mais detalhes."], ["Only on an HDR display.", "Только на экране с HDR.", "Лише на екрані з HDR.", "Só em telas com HDR."]],
        kind: OFF_ON,
        target: Target::Start,
        variable: "VICTORY_HDR",
        form: Form::One,
        small: false,
        hdr: false,
    },
    Row {
        key: "hdr_brightness",
        page: Page::Screen,
        name: ["HDR brightness", "Яркость HDR", "Яскравість HDR", "Brilho do HDR"],
        about: [["How bright the whole picture is with HDR.", "Яркость всей картинки с HDR.", "Яскравість усього зображення з HDR.", "O brilho da imagem inteira com HDR."], ["Lower it if the picture is too bright.", "Убавьте, если картинка слишком яркая.", "Зменште, якщо зображення надто яскраве.", "Diminua se a imagem estiver clara demais."]],
        kind: Kind::Bar { values: &[80.0, 90.0, 100.0, 110.0, 120.0, 130.0, 140.0, 150.0, 160.0, 170.0, 180.0, 190.0, 203.0], unit: [" nits", " нит", " ніт", " nits"], zero: None },
        target: Target::HdrWhite,
        variable: "VICTORY_HDR_LAYER_WHITE",
        form: Form::Number(203.0),
        small: true,
        hdr: true,
    },
    Row {
        key: "hdr_dark_areas",
        page: Page::Screen,
        name: ["Dark areas", "Тёмные места", "Темні місця", "Áreas escuras"],
        about: [["Lifts the dark parts of the picture with HDR.", "Высветляет тёмные места картинки с HDR.", "Висвітлює темні місця зображення з HDR.", "Clareia as partes escuras da imagem com HDR."], ["Lamps, signs and the sky stay as they are.", "Огни, вывески и небо остаются как есть.", "Вогні, вивіски й небо лишаються як є.", "Luzes, letreiros e o céu continuam iguais."]],
        kind: Kind::Bar { values: &[0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0], unit: NONE, zero: Some(["off", "выкл.", "вимк.", "desl."]) },
        target: Target::HdrShadows,
        variable: "VICTORY_HDR_SHADOWS",
        form: Form::Number(0.0),
        small: true,
        hdr: true,
    },
    Row {
        key: "sky_light",
        page: Page::Screen,
        name: ["Sky light", "Свет неба", "Світло неба", "Luz do céu"],
        about: [["The light of the open sky in the shade by day.", "Свет открытого неба в тени днём.", "Світло відкритого неба в тіні вдень.", "A luz do céu aberto na sombra, durante o dia."], ["More of it: streets and shade are lighter.", "Больше: улицы и тень светлее.", "Більше: вулиці й тінь світліші.", "Mais: ruas e sombras ficam mais claras."]],
        kind: Kind::Bar { values: &[0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0], unit: NONE, zero: Some(["off", "выкл.", "вимк.", "desl."]) },
        target: Target::SkyOpen,
        variable: "VICTORY_AMBIENT_OPEN",
        form: Form::First,
        small: true,
        hdr: false,
    },
    Row {
        key: "sky_light_limit",
        page: Page::Screen,
        name: ["Sky light limit", "Предел света неба", "Межа світла неба", "Limite da luz do céu"],
        about: [["Keeps rooms from getting too light when you walk in from the", "Не даёт комнатам светлеть слишком сильно, когда входишь", "Не дає кімнатам надто світлішати, коли заходиш", "Evita que os ambientes fiquem claros demais quando você entra"], ["street. Less: darker rooms.", "с улицы. Меньше: комнаты темнее.", "з вулиці. Менше: кімнати темніші.", "vindo da rua. Menos: ambientes mais escuros."]],
        kind: Kind::Bar { values: &[0.0, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0], unit: NONE, zero: Some(["none", "нет", "немає", "nenhum"]) },
        target: Target::SkyCap,
        variable: "VICTORY_AMBIENT_OPEN_CAP",
        form: Form::First,
        small: true,
        hdr: false,
    },
    effect("depth_of_field", "VICTORY_POSTFX_DOF", OFF_ON_A, ["Depth of field", "Глубина резкости", "Глибина різкості", "Profundidade de campo"], [["Blurs what is out of focus.", "Размывает то, что не в фокусе.", "Розмиває те, що не у фокусі.", "Desfoca o que está fora de foco."], ["Off: far houses and cars are sharper.", "Без неё дальние дома и машины чётче.", "Без неї далекі будинки й машини чіткіші.", "Sem ela, casas e carros distantes ficam mais nítidos."]]),
    effect("vignette", "VICTORY_POSTFX_VIGNETTE", OFF_ON_A, ["Vignette", "Виньетка", "Віньєтка", "Vinheta"], [["Darkens the corners of the picture a little.", "Слегка затемняет углы картинки.", "Трохи затемнює кути зображення.", "Escurece um pouco os cantos da imagem."], NONE]),
    effect("dark_edges", "VICTORY_POSTFX_DARK_EDGES", OFF_ON_AS, ["Dark edges of the picture", "Тёмные края кадра", "Темні краї кадру", "Bordas escuras"], [["Darkens the top and the bottom of the picture.", "Затемняет верх и низ картинки.", "Затемнює верх і низ зображення.", "Escurece a parte de cima e a de baixo da imagem."], NONE]),
    effect("heat_haze", "VICTORY_POSTFX_HEAT_HAZE", OFF_ON_AS, ["Heat haze", "Марево от жары", "Марево від спеки", "Ondas de calor"], [["The air trembles over hot roads and engines.", "Воздух дрожит над горячей дорогой и моторами.", "Повітря тремтить над гарячою дорогою та двигунами.", "O ar treme sobre o asfalto e os motores quentes."], NONE]),
    effect("aim_vignette", "VICTORY_POSTFX_AIM_VIGNETTE", OFF_ON_A, ["Vignette while aiming or speeding", "Виньетка при прицеливании", "Віньєтка під час прицілювання", "Vinheta ao mirar ou correr"], [["Darkens the edges while you aim or move fast.", "Затемняет края, когда целишься или быстро едешь.", "Затемнює краї, коли цілишся або швидко їдеш.", "Escurece as bordas quando você mira ou anda rápido."], NONE]),
    Row {
        key: "mouse_speed",
        page: Page::Controls,
        name: ["Mouse speed", "Скорость мыши", "Швидкість миші", "Velocidade do mouse"],
        about: [["How fast the camera turns when you move the mouse.", "Как быстро поворачивается камера от движения мыши.", "Як швидко повертається камера від руху миші.", "A velocidade com que a câmera gira quando você move o mouse."], NONE],
        kind: Kind::Bar { values: &[0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3, 1.4, 1.5, 1.75, 2.0, 2.5, 3.0], unit: NONE, zero: None },
        target: Target::MouseSpeed,
        variable: "VICTORY_MOUSE_SENS",
        form: Form::Number(1.0),
        small: true,
        hdr: false,
    },
    Row {
        key: "first_person",
        page: Page::Camera,
        name: ["First-person view", "Вид от первого лица", "Вид від першої особи", "Visão em primeira pessoa"],
        about: [["The view through the hero's eyes.", "Вид глазами героя.", "Вид очима героя.", "A visão pelos olhos do herói."], NONE],
        kind: OFF_ON_A,
        target: Target::FirstPerson,
        variable: crate::first_person::SWITCH,
        form: Form::One,
        small: false,
        hdr: false,
    },
    Row {
        key: "first_person_angle",
        page: Page::Camera,
        name: ["Field of view", "Угол обзора", "Кут огляду", "Campo de visão"],
        about: [["How much you see around you in the first-person view.", "Насколько широко видно вокруг в виде от первого лица.", "Наскільки широко видно довкола у виді від першої особи.", "O quanto você vê ao redor na visão em primeira pessoa."], ["Wider: you see more, and things look farther away.", "Больше угол: видно больше, но предметы кажутся дальше.", "Більший кут: видно більше, але предмети здаються далі.", "Mais aberto: você vê mais, mas tudo parece mais distante."]],
        kind: Kind::Bar { values: &[0.0, 70.0, 75.0, 80.0, 85.0, 90.0, 95.0, 100.0, 105.0, 110.0, 115.0, 120.0], unit: ["°", "°", "°", "°"], zero: Some(["usual", "обычный", "звичний", "padrão"]) },
        target: Target::FirstPersonAngle,
        variable: crate::first_person::ANGLE,
        form: Form::Number(0.0),
        small: true,
        hdr: false,
    },
];

impl Row {
    /// What the variable's text means; an unknown text is what the variable means unset.
    pub(super) fn read(&self, text: Option<&str>) -> f64 {
        let text = text.map(str::trim).filter(|t| !t.is_empty());
        let number = |t: &str| t.parse::<f64>().ok().filter(|n| n.is_finite());
        match self.form {
            Form::One => f64::from(u8::from(text.is_some_and(|t| t != "0"))),
            Form::UnlessZero => f64::from(u8::from(text != Some("0"))),
            Form::Generator => f64::from(u8::from(matches!(text, Some("1" | "mvfg" | "metalfx")))),
            Form::Number(unset) => text.and_then(number).unwrap_or(unset),
            Form::First => text.and_then(|t| number(t.split(',').next()?.trim())).unwrap_or(0.0),
        }
    }

    /// The variable's text for `value`, where it was `was`.
    pub(super) fn write(&self, value: f64, was: Option<&str>) -> String {
        match self.form {
            Form::One | Form::UnlessZero => String::from(if value == 0.0 { "0" } else { "1" }),
            Form::Generator if value == 0.0 => "0".into(),
            Form::Generator => was.map(str::trim).filter(|t| matches!(*t, "1" | "mvfg" | "metalfx")).unwrap_or("mvfg").into(),
            Form::Number(_) => value.to_string(),
            Form::First => match was.and_then(|t| t.split_once(',')).filter(|_| self.read(was) != 0.0) {
                Some((_, rest)) => format!("{value},{rest}"),
                None => value.to_string(),
            },
        }
    }

    /// The value one step up or down; a switch only turns over.
    pub(super) fn step(&self, value: f64, up: bool) -> f64 {
        match self.kind {
            Kind::Switch { .. } => f64::from(u8::from(value == 0.0)),
            Kind::Bar { values, .. } => {
                let next = if up { values.iter().find(|&&v| v > value + 1e-6) } else { values.iter().rev().find(|&&v| v < value - 1e-6) };
                next.copied().unwrap_or(value)
            }
        }
    }

    /// Whether the row can have `value` (of the file, which anyone may edit).
    pub(super) fn takes(&self, value: f64) -> bool {
        match self.kind {
            Kind::Switch { .. } => value == 0.0 || value == 1.0,
            Kind::Bar { values, .. } => value.is_finite() && value >= values[0] && value <= values[values.len() - 1],
        }
    }

    /// How far along `value` is, 0 to 1.
    pub(super) fn part(&self, value: f64) -> f64 {
        match self.kind {
            Kind::Switch { .. } => value,
            Kind::Bar { values, .. } => {
                let below = values.iter().filter(|&&v| v <= value + 1e-6).count().saturating_sub(1);
                below as f64 / (values.len() - 1) as f64
            }
        }
    }

    pub(super) fn words(&self, value: f64, lang: Lang) -> String {
        let l = lang as usize;
        match self.kind {
            Kind::Switch { off, on } => (if value == 0.0 { off } else { on })[l].into(),
            Kind::Bar { zero: Some(zero), .. } if value == 0.0 => zero[l].into(),
            Kind::Bar { unit, .. } => {
                let number = ((value * 100.0).round() / 100.0).to_string();
                format!("{}{}", if lang == Lang::En { number } else { number.replace('.', ",") }, unit[l])
            }
        }
    }
}
