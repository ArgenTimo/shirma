//! Picks plausible replacements.
//!
//! Names change word by word: the stem comes from a dictionary of the same declension, and the case ending
//! is carried over from the original. So «Ковалёвой» → «Дубровой», and «Ковалёв» → «Дубров».

use crate::lang::year_word;
use crate::lang::{Date, Lang, date_in_words, dates, distance, is_cyrillic, like_case, plain_date, skeleton};
use crate::rules::{Kind, numerals, written_dates};
use crate::xml::splice;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::LazyLock;

/// A simple generator: picking words needs no cryptographic strength, but tests need repeatability.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Declension type. Words of one type have the same sets of endings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    /// -ович / -евич
    PatronymicM,
    /// -овна / -евна
    PatronymicF,
    /// -ский / -ская
    Adjective,
    /// -ов / -ова
    Ov,
    /// -ин / -ина
    In,
    /// -ко
    Ko,
    /// noun ending in a consonant: Савчук, Минск
    Hard,
    /// ending in -ь: Гомель, Коваль
    Soft,
    /// ending in -а: Шульга, Полтава
    A,
    /// plural: Черновцы
    Plural,
    NameHard,
    NameJ,
    NameSoft,
    NameA,
    NameYa,
    LatinGivenM,
    LatinGivenF,
    LatinWord,
}

/// First names in the nominative: used to tell a first name from a surname and to find the gender.
const MALE: &str = "александр алексей анатолий андрей антон аркадий артем артур богдан борис вадим валентин валерий \
василий виктор виталий владимир владислав вячеслав геннадий георгий герман глеб григорий даниил денис дмитрий егор \
евгений иван игорь илья кирилл константин лев леонид максим марк матвей михаил николай олег павел петр роман руслан \
семен сергей станислав степан тарас тимофей федор эдуард юрий ярослав аляксандр аляксей анатоль андрэй барыс васіль \
віктар віталь уладзімір уладзіслаў генадзь георгій рыгор дзмітрый яўген ігар ілья канстанцін леанід мікалай мікола \
міхаіл міхась алег павел пётр сяргей сцяпан юрый яраслаў олександр олексій анатолій андрій борис вадим валентин \
валерій василь віктор віталій володимир владислав геннадій григорій данило дмитро євген іван ігор ілля кирило \
костянтин леонід максим михайло микола олег павло петро роман сергій станіслав тарас тимофій федір юрій ярослав \
богдан остап назар";
const FEMALE: &str = "александра алина алла анастасия анна валентина валерия вера вероника виктория галина дарья диана \
евгения екатерина елена елизавета жанна зинаида инна ирина карина кристина ксения лариса лидия лилия людмила маргарита \
марина мария надежда наталья наталия нина оксана олеся ольга полина раиса регина светлана софия софья снежана тамара \
татьяна юлия яна ярослава аляксандра аліна ала анастасія ганна валянціна валерыя вераніка вікторыя галіна дар'я \
яўгенія кацярына алена лізавета жана інна ірына карына крысціна ксенія ларыса лідзія людміла маргарыта марына марыя \
надзея наталля ніна аксана алеся вольга паліна раіса рэгіна святлана сафія таццяна юлія олександра аліна алла \
анастасія ганна валентина валерія віра вероніка вікторія дарія діана євгенія катерина олена єлизавета зінаїда інна \
ірина карина христина ксенія лариса лідія лілія людмила маргарита марина марія надія наталія ніна оксана олеся \
раїса світлана соломія софія тетяна юлія яна";

pub(crate) fn known_name(word: &str) -> Option<(bool, &'static str)> {
    let w = word.to_lowercase().replace('ё', "е");
    let fits = |n: &str| {
        let n = n.replace('ё', "е");
        if w == n {
            return true;
        }
        let base = n.trim_end_matches(['а', 'я', 'й', 'ь', 'о']);
        // «Павел» → «Павла»: a fleeting vowel.
        let fugitive = base.strip_suffix("ел").map(|b| format!("{b}л"));
        let tail = w.strip_prefix(base).or_else(|| fugitive.as_deref().and_then(|f| w.strip_prefix(f)));
        tail.is_some_and(|t| t.chars().count() <= 2 && t.chars().all(|c| "аяоеуюыиіїйємьў".contains(c)))
    };
    let pick = |list: &'static str| list.split_whitespace().find(|n| fits(n));
    match (pick(MALE), pick(FEMALE)) {
        (Some(m), Some(f)) => Some(if f.replace('ё', "е") == w { (false, f) } else { (true, m) }),
        (Some(m), None) => Some((true, m)),
        (None, Some(f)) => Some((false, f)),
        _ => None,
    }
}

/// Splits a word into stem and ending.
pub fn split(word: &str, given: bool) -> (Class, String, String) {
    let w = word.to_lowercase();
    let cut = |class: Class, stems: &[&str], endings: &[&str]| -> Option<(Class, String, String)> {
        for s in stems {
            for (i, _) in w.match_indices(s) {
                let end = i + s.len();
                if w[..i].chars().count() >= 2 && endings.contains(&&w[end..]) {
                    return Some((class, w[..end].to_string(), w[end..].to_string()));
                }
            }
        }
        None
    };
    if given && let Some((male, name)) = known_name(word) {
        let base_len = name.trim_end_matches(['а', 'я', 'й', 'ь', 'о']).chars().count();
        let mut stem: String = w.chars().take(base_len).collect();
        if name.contains("ел")
            && w.chars().count() > base_len - 1
            && !w.replace('ё', "е").starts_with(name)
            && name.ends_with("ел")
        {
            stem = w.chars().take(base_len - 1).collect();
        }
        let class = match (male, name.chars().last()) {
            (true, Some('й')) => Class::NameJ,
            (true, Some('ь')) => Class::NameSoft,
            (_, Some('а')) => Class::NameA,
            (_, Some('я')) => Class::NameYa,
            _ => Class::NameHard,
        };
        let ending = w[stem.len()..].to_string();
        return (class, stem, ending);
    }
    let masculine = ["", "а", "у", "ем", "ом", "е", "і", "ам"];
    let feminine = ["а", "ы", "и", "і", "е", "у", "ой", "ою", "ай", "аю", "о"];
    let adjective = [
        "ий", "и", "і", "ого", "ому", "им", "ім", "ом", "ая", "а", "ой", "ую", "у", "ою", "ої", "ій", "ага", "аму",
        "ым", "ай", "аю", "ое", "ае", "ий",
    ];
    let possessive =
        ["", "а", "у", "ым", "им", "ом", "е", "ой", "ы", "ою", "ої", "ай", "аю", "ую", "ім", "і", "ій", "о"];
    if given {
        // In a patronymic «ов/ев» is followed by «ич» or «на».
        let m = ["ович", "евич", "йович", "авіч", "евіч", "явіч", "ьевич", "евіч"];
        let f = ["овн", "евн", "івн", "ївн", "аўн", "еўн", "ичн", "ічн", "яўн"];
        if let Some(x) = cut(Class::PatronymicM, &m, &masculine).or_else(|| cut(Class::PatronymicF, &f, &feminine)) {
            return x;
        }
    }
    cut(Class::Adjective, &["ск", "цк", "зк"], &adjective)
        .or_else(|| cut(Class::Ov, &["ов", "ев", "ёв", "ав", "яв", "аў", "оў", "еў", "ёў"], &possessive))
        .or_else(|| cut(Class::In, &["ин", "ын", "ін", "їн"], &possessive))
        .or_else(|| cut(Class::Ko, &["енк", "анк", "ейк"], &["о", "а"]))
        .unwrap_or_else(|| {
            for (class, endings) in [
                (Class::Soft, &["ь"][..]),
                (Class::A, &["ой", "ою", "ай", "аю"][..]),
                (Class::Hard, &["ом", "ем", "ам"][..]),
                (Class::Plural, &["ы", "и", "ах", "ами", "цы"][..]),
                (Class::A, &["а", "я"][..]),
                (Class::Hard, &["у", "е", "і"][..]),
            ] {
                for e in endings {
                    if let Some(s) = w.strip_suffix(e)
                        && s.chars().count() >= 3
                    {
                        return (class, s.to_string(), (*e).to_string());
                    }
                }
            }
            (Class::Hard, w.clone(), String::new())
        })
}

const ROOTS: [&str; 24] = [
    "дубр",
    "ветр",
    "озер",
    "сосн",
    "кедр",
    "горн",
    "клен",
    "полян",
    "ворон",
    "тополь",
    "ракит",
    "лугов",
    "рябк",
    "сад",
    "верб",
    "ольх",
    "зубр",
    "сокол",
    "лебед",
    "мороз",
    "грач",
    "чайк",
    "снегир",
    "журавл",
];
const PREFIXES: [&str; 5] = ["", "за", "под", "над", "пере"];

fn pool(class: Class, lang: Lang) -> Vec<String> {
    let words = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    let roots = |suffix: &str| {
        PREFIXES
            .iter()
            .flat_map(|p| ROOTS.iter().map(move |r| format!("{p}{}", r.trim_end_matches('ь'))))
            .map(|r| format!("{r}{suffix}"))
            .collect::<Vec<_>>()
    };
    let list = match (class, lang) {
        (Class::PatronymicM, Lang::Be) => words(
            "аркадзевіч цімафеевіч антонавіч германавіч лявонавіч захаравіч макаравіч эдуардавіч робертавіч давыдавіч нестаравіч альбертавіч",
        ),
        (Class::PatronymicM, Lang::Uk) => words(
            "аркадійович тимофійович антонович германович захарович левкович макарович едуардович робертович давидович несторович альбертович",
        ),
        (Class::PatronymicM, _) => words(
            "аркадьевич тимофеевич антонович германович захарович львович макарович эдуардович робертович давыдович несторович альбертович",
        ),
        (Class::PatronymicF, Lang::Be) => words(
            "аркадзеўн цімафееўн антонаўн германаўн лявонаўн захараўн макараўн эдуардаўн робертаўн давыдаўн нестараўн альбертаўн",
        ),
        (Class::PatronymicF, Lang::Uk) => words(
            "аркадіївн тимофіївн антонівн германівн захарівн левківн макарівн едуардівн робертівн давидівн несторівн альбертівн",
        ),
        (Class::PatronymicF, _) => words(
            "аркадьевн тимофеевн антоновн германовн захаровн львовн макаровн эдуардовн робертовн давыдовн несторовн альбертовн",
        ),
        (Class::NameHard, Lang::Be) => {
            words("антон герман захар макар нестар клім эдуард роберт альберт давыд феафан рудольф")
        }
        (Class::NameHard, Lang::Uk) => {
            words("антон герман захар макар нестор клим едуард роберт альберт давид феофан рудольф")
        }
        (Class::NameHard, _) => {
            words("антон герман захар макар нестор клим эдуард роберт альберт давыд феофан рудольф")
        }
        (Class::NameJ, Lang::Be) => words("мацве цімафе елісе макары дарафе"),
        (Class::NameJ, Lang::Uk) => words("матві тимофі єлисі макарі дорофі"),
        (Class::NameJ, _) => words("матве тимофе елисе макари дорофе"),
        (Class::NameSoft, _) => words("лазар шамил равил"),
        (Class::NameA, Lang::Be) => words("альбін эльвір сабін берт магд барбар стэл разалінд"),
        (Class::NameA, Lang::Uk) => words("альбін ельвір сабін берт магд барбар стелл розалінд"),
        (Class::NameA, _) => words("альбин эльвир сабин берт магд барбар стелл розалинд"),
        (Class::NameYa, Lang::Be) => words("аўрэлі эмілі клаўдзі стэфані карнэлі"),
        (Class::NameYa, Lang::Uk) => words("аврелі емілі клавді стефані корнелі"),
        (Class::NameYa, _) => words("аврели эмили клавди стефани корнели"),
        (Class::Adjective, _) => roots("овск"),
        (Class::Ov, _) => roots("ов"),
        (Class::In, _) => roots("ин"),
        (Class::Ko, _) => roots("енк"),
        (Class::Hard, _) => roots("ук"),
        (Class::Soft, _) => roots("опол"),
        (Class::A, _) => roots("ог"),
        (Class::Plural, _) => roots("ич"),
        (Class::LatinGivenM, Lang::It) => words("Matteo Davide Pietro Marcello Tommaso Edoardo Fabrizio Gaetano"),
        (Class::LatinGivenF, Lang::It) => words("Roberta Elisa Martina Silvia Federica Ornella Beatrice Loredana"),
        (Class::LatinGivenM, _) => words("Martin Howard Gordon Stuart Leonard Clifford Edmund Vincent"),
        (Class::LatinGivenF, _) => words("Helen Laura Monica Sandra Beatrice Florence Audrey Vivian"),
        (Class::LatinWord, Lang::It) => {
            let ends = ["elli", "ini", "etto", "oni", "aldi"];
            let starts =
                ["Bald", "Cors", "Fior", "Gremb", "Lombr", "Mont", "Pell", "Rav", "Salv", "Torr", "Vent", "Zamb"];
            ends.iter().flat_map(|e| starts.iter().map(move |s| format!("{s}{e}"))).collect()
        }
        (Class::LatinWord, _) => {
            let ends = ["well", "ford", "dale", "ham", "wick"];
            let starts = ["Hart", "Lang", "Pember", "Ash", "Brad", "Cot", "Dun", "Elm", "Farn", "Gris", "Holl", "Wex"];
            ends.iter().flat_map(|e| starts.iter().map(move |s| format!("{s}{e}"))).collect()
        }
    };
    list.into_iter().map(|w| spell(&w, class, lang)).collect()
}

/// Words for a document with more names than the dictionary has.
fn made_of_two(class: Class, lang: Lang) -> Vec<String> {
    let end = match class {
        Class::LatinGivenM | Class::LatinGivenF | Class::LatinWord => {
            let list = pool(Class::LatinWord, lang);
            return list.iter().flat_map(|a| list.iter().map(move |b| format!("{a}{}", b.to_lowercase()))).collect();
        }
        Class::PatronymicM => "ович",
        Class::PatronymicF => "овн",
        Class::NameJ => "е",
        Class::NameYa => "и",
        Class::NameA | Class::A => "ог",
        Class::Adjective => "овск",
        Class::Ov => "ов",
        Class::In => "ин",
        Class::Ko => "енк",
        _ => "ук",
    };
    let bare = |r: &str| r.trim_end_matches('ь').to_string();
    let pairs = ROOTS.iter().flat_map(|a| ROOTS.iter().map(move |b| (a, b))).filter(|(a, b)| a != b);
    pairs.map(|(a, b)| spell(&format!("{}о{}{end}", bare(a), bare(b)), Class::Ov, lang)).collect()
}

/// The roots are written in Russian; here they are converted to the letters of the target language.
fn spell(word: &str, class: Class, lang: Lang) -> String {
    let from_roots = matches!(
        class,
        Class::Adjective | Class::Ov | Class::In | Class::Ko | Class::Hard | Class::Soft | Class::A | Class::Plural
    );
    match lang {
        Lang::Be if from_roots => word.replace("овск", "оўск").replace('и', "і").replace("ере", "ера"),
        Lang::Uk if from_roots => word.replace("ин", "ін").replace("ракит", "ракіт"),
        _ => word.to_string(),
    }
}

/// Words that stay in place inside a name, address or title.
const KEEP: &str = "гр гражданин гражданина гражданину гражданином гражданке гражданка гражданки гражданку гражданкой \
громадянин громадянина громадянину громадянка громадянки громадянці грамадзянін грамадзяніна грамадзянка \
грамадзянкі citizen cittadino cittadina пан пана пані господин господина госпожа mr mrs ms miss dr sir sig sigra signor signora signore dott avv ing prof dal del della di da de dei \
van von la lo le il the of and e & \
оао ооо зао пао ао одо чуп чтуп уп руп куп чп ип таа аат зат тда пуп ат тов пат прат пп дп кп фоп ltd limited llp llc \
plc inc corp gmbh srl spa snc sas s r l p a n c \
банк банка банку банком компания общество предприятие прадпрыемства филиал управление министерство инспекция суд \
нотариальная контора отдел рувд ровд раус гровд увд загс района районный раёна області область области вобласць \
республика республики bank company court tribunale ministry inspectorate office cooperativa società banca comune \
ул улица вул вуліца вулиця пр проспект праспект пер переулок пл площадь плошча площа бул бульвар ш шоссе наб мкр \
д дом буд корп кв оф г м город горад місто via viale piazza corso largo vicolo street st road rd avenue ave lane \
drive close court square way place flat apt suite unit terrace quay";

pub(crate) fn keeps(word: &str) -> bool {
    static ALL: LazyLock<HashSet<&str>> = LazyLock::new(|| KEEP.split_whitespace().collect());
    ALL.contains(word.to_lowercase().as_str())
}

struct Words {
    /// (the whole word in five languages: be ru uk en it)
    rows: &'static [[&'static str; 5]],
}

/// Job titles: the stem without the ending, so that the case carries over from the original.
const POSITIONS: Words = Words {
    rows: &[
        ["каардынатар", "координатор", "координатор", "coordinator", "coordinatore"],
        ["інструктар", "инструктор", "інструктор", "instructor", "istruttore"],
        ["аператар", "оператор", "оператор", "operator", "operatore"],
        ["рэдактар", "редактор", "редактор", "editor", "redattore"],
        ["кансультант", "консультант", "консультант", "consultant", "consulente"],
        ["дыспетчар", "диспетчер", "диспетчер", "dispatcher", "addetto allo smistamento"],
        ["архіварыус", "архивариус", "архіваріус", "archivist", "archivista"],
        ["картограф", "картограф", "картограф", "cartographer", "cartografo"],
        ["біёлаг", "биолог", "біолог", "biologist", "biologo"],
        ["геолаг", "геолог", "геолог", "geologist", "geologo"],
        ["астраном", "астроном", "астроном", "astronomer", "astronomo"],
        ["хімік", "химик", "хімік", "chemist", "chimico"],
        ["фатограф", "фотограф", "фотограф", "photographer", "fotografo"],
        ["батанік", "ботаник", "ботанік", "botanist", "botanico"],
        ["метэаролаг", "метеоролог", "метеоролог", "meteorologist", "meteorologo"],
        ["лабарант", "лаборант", "лаборант", "laboratory assistant", "assistente di laboratorio"],
    ],
};

const ORGS: Words = Words {
    rows: &[
        ["Паўночны вецер", "Северный ветер", "Північний вітер", "North Wind", "Vento del Nord"],
        ["Сіні бераг", "Синий берег", "Синій берег", "Blue Shore", "Riva Azzurra"],
        ["Белы парус", "Белый парус", "Біле вітрило", "White Sail", "Vela Bianca"],
        ["Стары млын", "Старая мельница", "Старий млин", "Old Mill", "Vecchio Mulino"],
        ["Залаты колас", "Золотой колос", "Золотий колос", "Golden Ear", "Spiga d'Oro"],
        ["Ціхі сад", "Тихий сад", "Тихий сад", "Quiet Garden", "Giardino Quieto"],
        ["Медны ліхтар", "Медный фонарь", "Мідний ліхтар", "Copper Lantern", "Lanterna di Rame"],
        ["Высокая сасна", "Высокая сосна", "Висока сосна", "Tall Pine", "Pino Alto"],
        ["Чырвоны клён", "Красный клён", "Червоний клен", "Red Maple", "Acero Rosso"],
        ["Зялёная даліна", "Зелёная долина", "Зелена долина", "Green Valley", "Valle Verde"],
        ["Срэбная рака", "Серебряная река", "Срібна ріка", "Silver River", "Fiume d'Argento"],
        ["Чорны лебедзь", "Чёрный лебедь", "Чорний лебідь", "Black Swan", "Cigno Nero"],
        ["Каменны мост", "Каменный мост", "Кам'яний міст", "Stone Bridge", "Ponte di Pietra"],
        ["Зімовы шлях", "Зимний путь", "Зимовий шлях", "Winter Path", "Sentiero d'Inverno"],
    ],
};

/// Numbers in words: value and spelling.
const NUMBERS: [(u32, [&str; 5]); 6] = [
    (
        347,
        [
            "трыста сорак сем",
            "триста сорок семь",
            "триста сорок сім",
            "three hundred and forty-seven",
            "trecentoquarantasette",
        ],
    ),
    (
        216,
        ["дзвесце шаснаццаць", "двести шестнадцать", "двісті шістнадцять", "two hundred and sixteen", "duecentosedici"],
    ),
    (
        495,
        [
            "чатырыста дзевяноста пяць",
            "четыреста девяносто пять",
            "чотириста дев'яносто п'ять",
            "four hundred and ninety-five",
            "quattrocentonovantacinque",
        ],
    ),
    (
        568,
        [
            "пяцьсот шэсцьдзесят восем",
            "пятьсот шестьдесят восемь",
            "п'ятсот шістдесят вісім",
            "five hundred and sixty-eight",
            "cinquecentosessantotto",
        ],
    ),
    (
        673,
        [
            "шэсцьсот семдзесят тры",
            "шестьсот семьдесят три",
            "шістсот сімдесят три",
            "six hundred and seventy-three",
            "seicentosettantatré",
        ],
    ),
    (
        821,
        [
            "восемсот дваццаць адзін",
            "восемьсот двадцать один",
            "вісімсот двадцять один",
            "eight hundred and twenty-one",
            "ottocentoventuno",
        ],
    ),
];
const WRITTEN_DATES: [[&str; 5]; 4] = [
    [
        "дванаццатага мая дзве тысячы дваццаць першага года",
        "двенадцатого мая две тысячи двадцать первого года",
        "дванадцятого травня дві тисячі двадцять першого року",
        "the twelfth of May two thousand and twenty-one",
        "dodici maggio duemilaventuno",
    ],
    [
        "трэцяга жніўня дзве тысячы дзевятнаццатага года",
        "третьего августа две тысячи девятнадцатого года",
        "третього серпня дві тисячі дев'ятнадцятого року",
        "the third of August two thousand and nineteen",
        "tre agosto duemiladiciannove",
    ],
    [
        "дваццатага сакавіка дзве тысячы дваццаць другога года",
        "двадцатого марта две тысячи двадцать второго года",
        "двадцятого березня дві тисячі двадцять другого року",
        "the twentieth of March two thousand and twenty-two",
        "venti marzo duemilaventidue",
    ],
    [
        "восьмага лістапада дзве тысячы васямнаццатага года",
        "восьмого ноября две тысячи восемнадцатого года",
        "восьмого листопада дві тисячі вісімнадцятого року",
        "the eighth of November two thousand and eighteen",
        "otto novembre duemiladiciotto",
    ],
];

fn column(lang: Lang) -> usize {
    match lang {
        Lang::Be => 0,
        Lang::Ru => 1,
        Lang::Uk => 2,
        Lang::En => 3,
        Lang::It => 4,
    }
}

/// How a mock from the dictionary may be translated: all five languages.
pub fn translations(mock: &str) -> Vec<&'static str> {
    let m = mock.to_lowercase();
    let bare = m.trim_matches(|c: char| !c.is_alphanumeric());
    let rows = POSITIONS.rows.iter().chain(ORGS.rows).chain(NUMBERS.iter().map(|(_, r)| r)).chain(&WRITTEN_DATES);
    for row in rows {
        if row.iter().any(|w| {
            let w = w.to_lowercase();
            bare == w || bare.contains(&format!("{w}\"")) || bare.contains(&w)
        }) {
            return row.to_vec();
        }
    }
    Vec::new()
}

pub struct Mocker {
    lang: Lang,
    rng: Rng,
    seed: u64,
    days: i64,
    /// Ready replacements: one original, one mock.
    done: BTreeMap<(Kind, String), String>,
    /// Stem of the original → stem of the mock.
    stems: BTreeMap<String, String>,
    /// The declension inferred from all forms of the word in the document.
    classes: BTreeMap<String, Class>,
    initials: BTreeMap<char, char>,
    used: BTreeSet<String>,
    used_skeletons: BTreeSet<String>,
    mock_skeletons: BTreeSet<String>,
    /// Number of a mock → its original: two originals must not share it.
    numbers: BTreeMap<String, String>,
    /// Numbers that stay visible in the document: a short mock must differ from them.
    visible: BTreeSet<String>,
    /// Where each group of close dates begins (in days) and its own shift.
    groups: Vec<(i64, i64)>,
    /// The document in lower case: invented addresses must not occur in it.
    document: String,
    /// Words of the original: a mock must not match them.
    taken: BTreeSet<String>,
    counter: usize,
}

impl Mocker {
    pub fn new(lang: Lang, seed: u64, document: &str) -> Self {
        let mut rng = Rng::new(seed);
        let sign = if rng.below(2) == 0 { -1 } else { 1 };
        // Not a multiple of a week or month; event order is kept because the whole document has one shift.
        let days = sign * (47 + rng.below(280) as i64);
        let taken: BTreeSet<String> = document
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| w.chars().count() > 2)
            .map(str::to_lowercase)
            .collect();
        let used_skeletons = taken.iter().map(|w| skeleton(w)).collect();
        Self {
            lang,
            rng,
            seed,
            days,
            done: BTreeMap::new(),
            stems: BTreeMap::new(),
            classes: BTreeMap::new(),
            initials: BTreeMap::new(),
            used: BTreeSet::new(),
            used_skeletons,
            mock_skeletons: BTreeSet::new(),
            numbers: BTreeMap::new(),
            visible: BTreeSet::new(),
            groups: Vec::new(),
            document: document.to_lowercase(),
            taken,
            counter: 0,
        }
    }

    /// The text around the hidden places.
    pub fn stays_visible(&mut self, text: &str) {
        self.visible.extend(number_groups(text));
    }

    /// Dates far from each other move apart: a period that is easy to guess must not give away a birth date.
    /// The gap between groups is much longer than any shift, so the order of dates is kept.
    fn learn_dates(&mut self, surfaces: &[(Kind, String)]) {
        const GAP: i64 = 5 * 365;
        let of = |s: &str| date_in_words(s).into_iter().chain(dates(s).into_iter().map(|d| d.date)).collect::<Vec<_>>();
        let mut days: Vec<i64> = surfaces
            .iter()
            .filter(|(k, _)| *k == Kind::Date)
            .flat_map(|(_, s)| of(s))
            .filter_map(Date::number)
            .collect();
        days.sort_unstable();
        days.dedup();
        let mut last = None;
        for day in days {
            if last.is_none_or(|l| day - l >= GAP) {
                let mut shift = self.days;
                while self.groups.iter().any(|(_, s)| *s == shift) {
                    shift = (47 + self.rng.below(280) as i64) * if self.rng.below(2) == 0 { -1 } else { 1 };
                }
                self.groups.push((day, shift));
            }
            last = Some(day);
        }
    }

    /// Every mock has its own start of the generator, so a mark added elsewhere does not change the other mocks:
    /// a translation of a file saved earlier still fits.
    fn start(&mut self, original: &str) {
        // One-way: whoever knows one hidden word and its mock learns neither the seed nor the other words.
        let digest = Sha256::new().chain_update(self.seed.to_le_bytes()).chain_update(original).finalize();
        self.rng = Rng::new(digest.iter().take(8).fold(0, |n, b| n << 8 | u64::from(*b)));
    }

    /// Whether a mock with numbers can be told from everything else in the document.
    fn distinct(&self, kind: Kind, original: &str, mock: &str) -> bool {
        let pairs: Vec<(String, String)> = if kind == Kind::Address {
            number_groups(mock).into_iter().zip(number_groups(original)).collect()
        } else {
            vec![(solid(mock), solid(original))]
        };
        pairs.iter().enumerate().all(|(i, (m, o))| {
            let short = m.chars().count() < 5;
            !(short && self.visible.contains(m))
                && self.numbers.get(m).is_none_or(|known| known == o)
                && pairs[..i].iter().all(|(m2, o2)| m2 != m || o2 == o)
        })
    }

    /// A numbered key: it hides the data when no plausible mock can be made.
    pub fn key(&mut self, kind: Kind, original: &str) -> String {
        loop {
            self.counter += 1;
            let key = format!("X{:04}", self.counter);
            if key != original && !self.document.contains(&key.to_lowercase()) && self.used.insert(key.clone()) {
                let name = original.split_whitespace().collect::<Vec<_>>().join(" ");
                self.done.insert((kind, name), key.clone());
                return key;
            }
        }
    }

    /// A domain reserved for examples that the document does not mention.
    fn domain(&self) -> Option<&'static str> {
        const DOMAINS: [&str; 5] = ["example.org", "example.net", "example.com", "sample.example", "demo.example"];
        DOMAINS.into_iter().find(|d| !self.document.contains(d))
    }

    /// Looks at all names in advance: «Шульга» alone does not reveal the declension, «Шульгой» does.
    pub fn learn(&mut self, surfaces: &[(Kind, String)]) {
        self.learn_dates(surfaces);
        for (kind, s) in surfaces {
            if !matches!(kind, Kind::Person | Kind::City | Kind::Address | Kind::Org) {
                continue;
            }
            for (i, w) in name_words(s).into_iter().enumerate() {
                if !w.chars().any(is_cyrillic) {
                    continue;
                }
                let (class, stem, ending) = split(w, *kind == Kind::Person && (i > 0 || known_name(w).is_some()));
                // «-ой» and «-ом» tell the declension more precisely than «-а» and «-у».
                let sure = ending.chars().count() >= 2 || ending == "ь";
                let stem = root(stem);
                match self.classes.get(&stem) {
                    Some(_) if !sure => {}
                    _ => {
                        self.classes.insert(stem, class);
                    }
                }
            }
            if *kind == Kind::Person && s.split_whitespace().count() > 1 {
                self.start(s);
                self.person(s);
            }
        }
    }

    pub fn mock(&mut self, kind: Kind, original: &str) -> String {
        let key = (kind, original.split_whitespace().collect::<Vec<_>>().join(" "));
        if let Some(m) = self.done.get(&key) {
            return m.clone();
        }
        self.start(&key.1);
        let mut mock = original.to_string();
        let numeric = original.contains(|c: char| c.is_ascii_digit())
            && matches!(
                kind,
                Kind::Address | Kind::Amount | Kind::Number | Kind::Account | Kind::DocNumber | Kind::Phone
            );
        let mut unique = false;
        // There are few one-digit numbers. When they run out, the mock gets one digit more.
        let bare = original.len() < 4 && !original.starts_with('0') && original.chars().all(|c| c.is_ascii_digit());
        for attempt in 0..300 {
            if !numeric && attempt >= 20 {
                break;
            }
            mock = match kind {
                Kind::Person => {
                    let name = self.person(original);
                    if name.contains(|c: char| c.is_ascii_digit()) { self.digits(&name, false) } else { name }
                }
                Kind::City | Kind::Other => self.proper(original),
                Kind::Address => {
                    let words = self.proper(original);
                    self.digits(&words, false)
                }
                Kind::Org => self.org(original),
                Kind::Position => self.position(original),
                Kind::Date => self.date(original),
                Kind::Amount | Kind::Number => {
                    if original.chars().any(|c| c.is_ascii_digit()) {
                        let longer = if bare && attempt >= 60 { format!("{original}1") } else { original.to_string() };
                        self.digits(&longer, false)
                    } else {
                        self.written_number(original)
                    }
                }
                Kind::Account | Kind::DocNumber | Kind::Phone => self.digits(original, true),
                Kind::Email => {
                    self.counter += 1;
                    self.domain().map_or_else(String::new, |d| format!("contact{}@{d}", self.counter))
                }
                Kind::Url => {
                    self.counter += 1;
                    self.domain().map_or_else(String::new, |d| format!("https://{d}/{}", self.counter))
                }
            };
            // Names are built from words that are already unique; numbers are compared whole.
            let clear = !numeric || self.distinct(kind, original, &mock);
            // Two ways to write one date have one mock.
            let date = kind == Kind::Date && !dates(&mock).is_empty();
            if mock != original && clear && (is_wordy(kind) || self.used.insert(mock.clone()) || date) {
                unique = true;
                break;
            }
        }
        // Nothing plausible came out: a plain numbered key hides the data just as well and is found again.
        // An address keeps its invented street even when a house number repeats: the street tells them apart.
        if mock == original || mock.trim().is_empty() || !unique && !is_wordy(kind) && kind != Kind::Address {
            return self.key(kind, original);
        }
        if numeric {
            if kind == Kind::Address {
                let pairs: Vec<_> = number_groups(&mock).into_iter().zip(number_groups(original)).collect();
                self.numbers.extend(pairs);
            } else {
                self.numbers.insert(solid(&mock), solid(original));
            }
        }
        self.done.insert(key, mock.clone());
        mock
    }

    fn fresh(&mut self, class: Class, avoid: &str) -> String {
        let list = pool(class, self.lang);
        // Simple words first, then prefixed ones: «Дубров» is better than «Поддубров».
        let plain = list.len().min(ROOTS.len());
        let start = self.rng.below(plain);
        let order: Vec<&String> = list[..plain].iter().cycle().skip(start).take(plain).chain(&list[plain..]).collect();
        let begin = |w: &str| w.to_lowercase().chars().take(4).collect::<String>();
        // One letter apart, two names could be taken for each other in another alphabet.
        let near = |w: &str| {
            let s = skeleton(w);
            self.mock_skeletons.iter().any(|m| distance(m, &s) <= 1)
        };
        let ok = |w: &String, strict: bool| {
            let l = w.to_lowercase();
            l != avoid.to_lowercase()
                && !self.used.contains(&l)
                && !self.taken.iter().any(|t| t.starts_with(&l))
                && (!strict
                    || !self.used_skeletons.contains(&skeleton(w))
                        && !near(w)
                        && !self.used.iter().any(|u| begin(u) == begin(w)))
        };
        let word = order
            .iter()
            .find(|w| ok(w, true))
            .or_else(|| order.iter().find(|w| ok(w, false)))
            .map(|w| (*w).clone())
            // The dictionary is over: two people must never share a mock, so the word is made of two roots.
            .or_else(|| made_of_two(class, self.lang).into_iter().find(|w| ok(w, false)))
            .unwrap_or_else(|| list[start].clone());
        self.mock_skeletons.insert(skeleton(&word));
        self.used.insert(word.to_lowercase());
        self.used_skeletons.insert(skeleton(&word));
        word
    }

    fn word(&mut self, word: &str, given: bool, latin_class: Class) -> String {
        if !word.chars().any(is_cyrillic) {
            let key = word.to_lowercase();
            if !self.stems.contains_key(&key) {
                let m = self.fresh(latin_class, word);
                self.stems.insert(key.clone(), m);
            }
            return like_case_latin(word, &self.stems[&key]);
        }
        let (guess, mut stem, mut ending) = split(word, given);
        // «Кавалёў» and «Кавалёва» are one surname.
        let short_u = stem.ends_with('ў');
        stem = root(stem);
        let mut class = guess;
        // Another form of the same word was already seen with a longer or shorter stem.
        let lower = word.to_lowercase();
        if !self.stems.contains_key(&stem)
            && let Some(known) = self
                .stems
                .keys()
                .filter(|k| {
                    lower.starts_with(k.as_str())
                        && k.chars().count() >= 4
                        && lower[k.len()..].chars().count() <= 3
                        && k.chars().any(is_cyrillic)
                })
                .max_by_key(|k| k.len())
        {
            ending = lower[known.len()..].to_string();
            stem = known.clone();
        }
        if let Some(c) = self.classes.get(&stem) {
            class = *c;
        }
        if !self.stems.contains_key(&stem) {
            let m = self.fresh(class, &stem);
            self.stems.insert(stem.clone(), m);
        }
        let mock_stem = self.stems[&stem].clone();
        let sample = if short_u { stem.trim_end_matches('в').to_string() + "ў" } else { stem };
        like_case(word, &join(&mock_stem, &ending, &sample, self.lang))
    }

    fn initial(&mut self, c: char) -> char {
        if let Some(m) = self.initials.get(&c) {
            return *m;
        }
        let letters: Vec<char> = if is_cyrillic(c) { "АБВГДЗКЛМНПРСТ" } else { "ABCDEFGLMNPRST" }.chars().collect();
        let start = self.rng.below(letters.len());
        let used: Vec<char> = self.initials.values().copied().collect();
        let pick = (0..letters.len())
            .map(|i| letters[(start + i) % letters.len()])
            .find(|l| *l != c && !used.contains(l))
            .unwrap_or(letters[start]);
        self.initials.insert(c, pick);
        pick
    }

    fn person(&mut self, original: &str) -> String {
        let words = name_words(original);
        let latin: Vec<&str> = words
            .iter()
            .copied()
            .filter(|w| !keeps(w) && w.chars().count() > 1 && !w.chars().any(is_cyrillic))
            .collect();
        let feminine_title = original
            .split(|c: char| !c.is_alphabetic())
            .any(|w| matches!(w.to_lowercase().as_str(), "mrs" | "ms" | "miss" | "signora"));
        let has_surname = words.len() > 1;
        let mut out = String::new();
        let mut index = 0;
        for piece in pieces(original) {
            let count = piece.chars().count();
            if !piece.chars().next().is_some_and(char::is_alphabetic) || keeps(piece) {
                out.push_str(piece);
                continue;
            }
            if count == 1 {
                let c = piece.chars().next().expect("one letter");
                out.push(if c.is_uppercase() { self.initial(c) } else { c });
                continue;
            }
            let first_latin = latin.len() > 1 && latin.first() == Some(&piece);
            let class = match (first_latin, feminine_title || is_latin_female(piece)) {
                (true, true) => Class::LatinGivenF,
                (true, false) => Class::LatinGivenM,
                _ => Class::LatinWord,
            };
            let given = has_surname && index > 0 || known_name(piece).is_some();
            let mock = self.word(piece, given, class);
            // One person's initials must match their new name.
            if given || first_latin {
                let (a, b) = (piece.chars().next(), mock.chars().next());
                if let (Some(a), Some(b)) = (a, b) {
                    self.initials.entry(a).or_insert(b);
                }
            }
            out.push_str(&mock);
            index += 1;
        }
        out
    }

    /// Cities, streets, other names: words with a capital letter change.
    fn proper(&mut self, original: &str) -> String {
        let mut out = String::new();
        let mut changed = false;
        let parts = pieces(original);
        for (i, piece) in parts.iter().enumerate() {
            let upper = piece.chars().next().is_some_and(char::is_uppercase);
            // Letters right next to digits are a code ("BS1 6QT"), not a word.
            let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
            let code =
                i > 0 && digit(parts[i - 1].chars().last()) || digit(parts.get(i + 1).and_then(|p| p.chars().next()));
            if upper && code {
                out.push_str(&self.digits(piece, true));
                changed = true;
            } else if upper && piece.chars().count() > 1 && !keeps(piece) {
                out.push_str(&self.word(piece, false, Class::LatinWord));
                changed = true;
            } else {
                out.push_str(piece);
            }
        }
        if !changed {
            // Nothing is capitalised: any of the words may be the name, so all of them change.
            out = parts
                .iter()
                .enumerate()
                .map(|(i, piece)| {
                    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
                    let code = i > 0 && digit(parts[i - 1].chars().last())
                        || digit(parts.get(i + 1).and_then(|p| p.chars().next()));
                    let word = piece.chars().next().is_some_and(char::is_alphabetic) && piece.chars().count() > 2;
                    if word && !code && !keeps(piece) {
                        self.word(piece, false, Class::LatinWord)
                    } else {
                        (*piece).to_string()
                    }
                })
                .collect();
        }
        if out.chars().any(|c| c.is_ascii_digit()) { self.digits(&out, false) } else { out }
    }

    fn org(&mut self, original: &str) -> String {
        const OPEN: [char; 4] = ['«', '“', '„', '"'];
        const CLOSE: [char; 4] = ['»', '”', '“', '"'];
        if let Some(a) = original.find(OPEN)
            && let Some(b) = original.rfind(CLOSE)
            && b > a
        {
            let inner = a + original[a..].chars().next().map_or(1, char::len_utf8);
            if inner < b {
                let head = self.proper_or_keep(&original[..inner]);
                let tail = self.proper_or_keep(&original[b..]);
                return format!("{head}{}{tail}", self.org_name());
            }
        }
        let latin = !original.chars().any(is_cyrillic);
        if latin {
            // Only the legal form at the very end stays; everything before it is replaced whole.
            let tail = legal_form(original);
            let head = &original[..original.len() - tail.len()];
            let first = name_words(head).first().is_some_and(|w| !keeps(w));
            if first {
                return format!("{}{tail}", self.org_name());
            }
        }
        self.proper(original)
    }

    fn proper_or_keep(&mut self, text: &str) -> String {
        if text.chars().any(char::is_alphabetic) { self.proper(text) } else { text.to_string() }
    }

    fn org_name(&mut self) -> String {
        let n = ORGS.rows.len();
        let start = self.rng.below(n);
        // A word of the name must not occur in the document in any case.
        let clear = |name: &str| {
            name_words(name).into_iter().filter(|w| w.chars().count() >= 4).all(|w| {
                let stem = split(w, false).1;
                !self.taken.iter().any(|t| t.starts_with(&stem))
            })
        };
        let names: Vec<&str> =
            (0..n).map(|i| ORGS.rows[(start + i) % n][column(self.lang)]).filter(|name| clear(name)).collect();
        for name in &names {
            if self.used.insert(name.to_lowercase()) {
                return (*name).to_string();
            }
        }
        if self.lang.is_slavic() {
            let end = if self.lang == Lang::Be { "і" } else { "ий" };
            like_case("Аб", &format!("{}{end}", self.fresh(Class::Adjective, "")))
        } else {
            self.fresh(Class::LatinWord, "")
        }
    }

    fn position(&mut self, original: &str) -> String {
        let start = self.rng.below(POSITIONS.rows.len());
        let row = (0..POSITIONS.rows.len()).map(|i| POSITIONS.rows[(start + i) % POSITIONS.rows.len()]).find(|r| {
            let word = r[column(self.lang)];
            // A visible «оператор» would be taken for the mock.
            let seen = self.taken.iter().any(|t| word.split(' ').any(|w| t.starts_with(w)));
            !self.used.contains(word) && !seen
        });
        // All of them are used: a numbered key will be made.
        let Some(row) = row else { return original.to_string() };
        let word = row[column(self.lang)];
        self.used.insert(word.to_string());
        if !self.lang.is_slavic() {
            return like_case_latin(original, word);
        }
        // The main word comes after the adjectives: «галоўнага бухгалтара».
        let adjective = |w: &str| {
            ["ый", "ий", "ой", "ая", "ого", "его", "ому", "ему", "ым", "ага", "аму", "ої", "ою", "ую", "ім", "им"]
                .iter()
                .any(|e| w.ends_with(e))
        };
        let words = name_words(original);
        let head = words.iter().find(|w| !adjective(&w.to_lowercase())).or(words.first()).copied().unwrap_or("");
        let (_, _, ending) = split(head, false);
        let ending =
            if ["а", "у", "ом", "ем", "е", "ам"].contains(&ending.as_str()) { ending } else { String::new() };
        let ending = if ending == "ем" { "ом".to_string() } else { ending };
        let sample = original.chars().next().is_some_and(char::is_uppercase);
        let mock = format!("{word}{ending}");
        if sample { like_case("Аб", &mock) } else { mock }
    }

    fn date(&mut self, original: &str) -> String {
        if !written_dates(original).is_empty() || dates(original).is_empty() && date_in_words(original).is_some() {
            // A date in words (even partly) becomes an ordinary one: otherwise some of the words would stay real.
            let random = Date {
                day: Some(1 + self.rng.below(28) as u32),
                month: 1 + self.rng.below(12) as u32,
                year: Some(1990 + self.rng.below(35) as i32),
            };
            // The same date in digits elsewhere must get the same mock.
            let date = date_in_words(original).map_or(random, |d| self.shift(d));
            return plain_date(date, self.lang) + year_word(original).unwrap_or("");
        }
        let found = dates(original);
        if !found.is_empty() {
            // Numbers and names outside the dates may have got into the finding: change them too.
            let mut out = String::new();
            let mut pos = 0;
            for d in &found {
                let between = original[pos..d.range.start].to_string();
                out.push_str(&self.around_date(&between));
                let part = &original[d.range.clone()];
                let inner = &dates(part)[0];
                out.push_str(&splice(part, inner.edits(part, self.shift(inner.date), self.lang)));
                pos = d.range.end;
            }
            let rest = original[pos..].to_string();
            out.push_str(&self.around_date(&rest));
            return out;
        }
        if original.chars().any(|c| c.is_ascii_digit()) {
            return self.digits(original, false);
        }
        // A term in words and a date in words are told apart by a month name or the word «год».
        let lower = original.to_lowercase();
        let is_date = ["год", "рок", "лют", "мая", "жніўн", "січ", "of ", "duemila", "тысяч", "тисяч"]
            .iter()
            .any(|m| lower.contains(m));
        let long = name_words(original).len() >= 4 || lower.contains("duemila");
        if is_date && long {
            let i = self.rng.below(WRITTEN_DATES.len());
            return like_case(original, WRITTEN_DATES[i][column(self.lang)]);
        }
        self.written_number(original)
    }

    fn around_date(&mut self, text: &str) -> String {
        if !numerals(text).is_empty() {
            return format!(" {} ", self.written_number(text));
        }
        let names = name_words(text).iter().any(|w| w.chars().next().is_some_and(char::is_uppercase) && !keeps(w));
        if names || text.chars().any(|c| c.is_ascii_digit()) { self.proper(text) } else { text.to_string() }
    }

    fn written_number(&mut self, original: &str) -> String {
        let n = NUMBERS.len();
        let start = self.rng.below(n);
        let row = (0..n)
            .map(|i| NUMBERS[(start + i) % n])
            .find(|(v, _)| !self.used.contains(&v.to_string()))
            .unwrap_or(NUMBERS[start]);
        self.used.insert(row.0.to_string());
        like_case(original, row.1[column(self.lang)])
    }

    pub fn shift(&self, date: Date) -> Date {
        let group = date.number().and_then(|n| self.groups.iter().rev().find(|(start, _)| *start <= n));
        date.shift(group.map_or(self.days, |(_, shift)| *shift))
    }

    /// A login keeps no part of the name: three or more letters attached to digits change («melnikova85»).
    fn letters_by_digits(&mut self, text: &str) -> String {
        const UNITS: &str = "руб грн коп usd eur uah byn rub byr год года году year дней days кг";
        let mut out = String::new();
        let mut rest = text;
        while !rest.is_empty() {
            let solid = rest.chars().next().is_some_and(char::is_alphanumeric);
            let end = rest.find(|c: char| c.is_alphanumeric() != solid).unwrap_or(rest.len());
            let (token, tail) = rest.split_at(end);
            rest = tail;
            if !solid || !token.contains(|c: char| c.is_ascii_digit()) {
                out.push_str(token);
                continue;
            }
            let runs: Vec<&str> = token.split(|c: char| !c.is_alphabetic()).collect();
            let long = |r: &str| r.chars().count() >= 3 && !UNITS.split(' ').any(|u| u == r.to_lowercase());
            let mut vowel = false;
            let mut run = 0;
            for c in token.chars() {
                if !c.is_alphabetic() {
                    out.push(c);
                    run += 1;
                    continue;
                }
                if !long(runs[run]) {
                    out.push(c);
                    continue;
                }
                let list = match (is_cyrillic(c), vowel) {
                    (true, true) => "аеиоу",
                    (true, false) => "бвдзклмнпрст",
                    (false, true) => "aeiou",
                    (false, false) => "bdfklmnprstv",
                };
                vowel = !vowel;
                let small = c.to_lowercase().next().unwrap_or(c);
                let list: Vec<char> = list.chars().filter(|l| *l != small).collect();
                let new = list[self.rng.below(list.len())];
                out.extend(if c.is_uppercase() { new.to_uppercase().collect::<Vec<_>>() } else { vec![new] });
            }
        }
        out
    }

    fn digits(&mut self, original: &str, letters: bool) -> String {
        let original = &self.letters_by_digits(original);
        let mut out = String::new();
        let mut prev_digit = false;
        for (i, c) in original.char_indices() {
            if let Some(d) = c.to_digit(10) {
                // The leading digit does not become zero; a leading zero stays.
                let new = if prev_digit {
                    self.rng.below(10)
                } else if d == 0 {
                    0
                } else {
                    1 + (d as usize + self.rng.below(8)) % 9
                };
                out.push(char::from(b'0' + new as u8));
                prev_digit = true;
            } else {
                prev_digit = prev_digit && !c.is_alphabetic();
                // The two country letters at the start of an IBAN stay: they set the number's format.
                let country = original.len() > 14 && i < 2;
                if letters && c.is_ascii_uppercase() && !country {
                    out.push(char::from(b"ABCEHKMPTX"[self.rng.below(10)]));
                } else if letters && is_cyrillic(c) && c.is_uppercase() && !original.contains(char::is_lowercase) {
                    // Letters that sound and look the same in Latin, so the series is recognised in any translation.
                    let list: Vec<char> = "АЕКМОТ".chars().filter(|l| *l != c).collect();
                    out.push(list[self.rng.below(list.len())]);
                } else {
                    out.push(c);
                }
            }
        }
        out
    }
}

/// «Кавалёў» → «кавалёв»: the stem all forms of the surname share.
fn root(stem: String) -> String {
    match stem.strip_suffix('ў') {
        Some(s) => format!("{s}в"),
        None => stem,
    }
}

/// Letters and digits only.
fn solid(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_uppercase).collect()
}

fn number_groups(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|t| t.contains(|c: char| c.is_ascii_digit())).map(solid).collect()
}

/// The legal form at the end of a Latin name, with the space or comma before it.
fn legal_form(org: &str) -> &str {
    static FORM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i),?\s+(?:ltd|limited|llp|llc|plc|inc|corp|gmbh|ag|s\.?\s?r\.?\s?l|s\.?\s?p\.?\s?a|s\.?\s?n\.?\s?c|s\.?\s?a\.?\s?s)\.?$").expect("valid rule")
    });
    FORM.find(org).map_or("", |m| m.as_str())
}

fn is_latin_female(name: &str) -> bool {
    const LIST: &str = "margaret marguerite elizabeth alice jane anne catherine katherine mary emily grace charlotte \
    sophie kate susan karen helen ruth claire rachel sarah hannah judith janet joan irene beatrice adele agnese alice \
    priya amy lucy nancy dorothy abigail megan lauren gillian heather";
    const MALE_A: &str = "luca andrea nicola mattia elia joshua ezra";
    let n = name.to_lowercase();
    let has = |l: &str| l.split_whitespace().any(|w| w == n);
    has(LIST) || (n.ends_with('a') && !has(MALE_A))
}

pub(crate) fn is_wordy(kind: Kind) -> bool {
    matches!(kind, Kind::Person | Kind::City | Kind::Org | Kind::Position | Kind::Other)
}

fn like_case_latin(sample: &str, word: &str) -> String {
    let letters: Vec<char> = sample.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        word.to_uppercase()
    } else if letters.first().is_some_and(|c| c.is_lowercase()) {
        word.to_lowercase()
    } else {
        like_case("Aa", word)
    }
}

/// Adds an ending, adjusted for spelling rules.
pub(crate) fn join(mock: &str, ending: &str, original_stem: &str, lang: Lang) -> String {
    let last = mock.chars().last().unwrap_or(' ');
    let mut stem = mock.to_string();
    // Belarusian в/ў at the end of the stem follows the original.
    if original_stem.ends_with('ў') && last == 'в' {
        stem.pop();
        stem.push('ў');
    }
    let velar = "гкхжчшщ".contains(last);
    let ending = match (ending, lang) {
        ("ы", Lang::Ru | Lang::Be) if velar => if lang == Lang::Be { "і" } else { "и" }.to_string(),
        ("и", Lang::Ru) if !velar && !"иьйр".contains(last) && !original_stem.ends_with(['и', 'ь']) => {
            "ы".to_string()
        }
        (e, _) => e.to_string(),
    };
    format!("{stem}{ending}")
}

pub(crate) fn name_words(text: &str) -> Vec<&str> {
    pieces(text)
        .into_iter()
        .filter(|p| p.chars().next().is_some_and(char::is_alphabetic) && p.chars().count() > 1)
        .collect()
}

/// Splits into words and everything between them, losing nothing.
pub(crate) fn pieces(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut pos = 0;
    for w in crate::detect::words(text) {
        if w.start > pos {
            out.push(&text[pos..w.start]);
        }
        out.push(&text[w.clone()]);
        pos = w.end;
    }
    if pos < text.len() {
        out.push(&text[pos..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mocker(lang: Lang, document: &str, known: &[(Kind, &str)]) -> Mocker {
        let mut m = Mocker::new(lang, 7, document);
        m.learn(&known.iter().map(|(k, s)| (*k, s.to_string())).collect::<Vec<_>>());
        m
    }

    #[test]
    fn case_endings_move_to_the_new_name() {
        let forms = [(Kind::Person, "Ковалёва Ольга Павловна"), (Kind::Person, "Ковалёвой Ольге Павловне")];
        let mut m = mocker(Lang::Ru, "", &forms);
        let a = m.mock(Kind::Person, forms[0].1);
        let b = m.mock(Kind::Person, forms[1].1);
        let short = m.mock(Kind::Person, "Ковалёвой О.П.");
        let (a, b): (Vec<_>, Vec<_>) = (a.split(' ').collect(), b.split(' ').collect());
        assert!(a[0].ends_with("ова") && a[1].ends_with('а') && a[2].ends_with("вна"), "{a:?}");
        assert!(b[0].ends_with("овой") && b[1].ends_with('е') && b[2].ends_with("вне"), "{b:?}");
        let initial = |w: &str| w.chars().next().unwrap();
        assert_eq!(short, format!("{} {}.{}.", b[0], initial(a[1]), initial(a[2])));
    }

    #[test]
    fn declension_is_learned_from_another_form() {
        let mut m = mocker(Lang::Ru, "", &[(Kind::Person, "Шульга"), (Kind::Person, "Шульгой")]);
        let a = m.mock(Kind::Person, "Шульга");
        let b = m.mock(Kind::Person, "Шульгой");
        assert_eq!(a.strip_suffix('а'), b.strip_suffix("ой"), "{a} {b}");
    }

    #[test]
    fn nothing_survives_inside_a_wider_finding() {
        let mut m = mocker(Lang::En, "", &[]);
        let org = m.mock(Kind::Org, "Smith and Walker Bank of Leeds Ltd");
        assert!(!org.contains("Walker") && !org.contains("Leeds") && org.ends_with(" Ltd"), "{org}");
        let date = m.mock(Kind::Date, "12 May 2020, Walker, no. 48213");
        assert!(!date.contains("Walker") && !date.contains("48213"), "{date}");
        let mut m = mocker(Lang::Ru, "", &[]);
        for t in ["двадцать шестого апреля 2024 года", "двадцать шестого апреля две тысячи двадцать четвёртого года"]
        {
            let d = m.mock(Kind::Date, t);
            assert!(!d.contains("двадцат") && dates(&d).len() == 1, "{t}: {d}");
        }
        let low = m.mock(Kind::Person, "ковалевич игорь");
        assert!(!low.contains("ковалевич") && !low.contains("игорь"), "{low}");
        assert!(m.mock(Kind::Person, "гражданин Зуев").starts_with("гражданин "));
    }

    #[test]
    fn town_keeps_one_replacement_in_all_cases_and_postcodes_stay_codes() {
        let mut m = mocker(Lang::Ru, "", &[(Kind::City, "Гомеля"), (Kind::City, "Гомель")]);
        let (a, b) = (m.mock(Kind::City, "Гомель"), m.mock(Kind::City, "Гомеля"));
        assert_eq!(a.strip_suffix('ь').unwrap(), b.strip_suffix('я').unwrap());
        let code = mocker(Lang::En, "", &[]).mock(Kind::Address, "BS1 6QT");
        assert_eq!(code.len(), 7, "{code}");
    }

    #[test]
    fn nothing_of_the_original_is_left_on_the_whole_corpus() {
        for raw in [
            include_str!("../../../tests/fixtures/synthetic/corpus.json"),
            include_str!("../../../tests/fixtures/synthetic/control.json"),
        ] {
            let docs: BTreeMap<String, String> = serde_json::from_str(raw).unwrap();
            for (code, text) in docs {
                let mut m = Mocker::new(Lang::from_code(&code).unwrap(), 3, &text);
                for part in text.split("[[").skip(1) {
                    let (kind, value) = part.split_once("]]").unwrap().0.split_once('|').unwrap();
                    let kind = match kind {
                        "PERSON" => Kind::Person,
                        "ORG" => Kind::Org,
                        "ADDRESS" => Kind::Address,
                        "CITY" => Kind::City,
                        "DATE" => Kind::Date,
                        "AMOUNT" => Kind::Amount,
                        "ACCOUNT" => Kind::Account,
                        "DOCNUM" => Kind::DocNumber,
                        "PHONE" => Kind::Phone,
                        "EMAIL" => Kind::Email,
                        "POSITION" => Kind::Position,
                        _ => Kind::Number,
                    };
                    let mock = m.mock(kind, value);
                    assert_ne!(mock, value);
                    assert_eq!(mock, m.mock(kind, value), "one original, one mock");
                    if matches!(kind, Kind::Person | Kind::City | Kind::Address) {
                        for w in name_words(value).into_iter().filter(|w| !keeps(w) && w.chars().count() > 3) {
                            assert!(!mock.contains(w), "{value} → {mock}");
                        }
                    }
                    if std::env::var("SHOW").is_ok() {
                        println!("{code} {kind:?}: {value} → {mock}");
                    }
                }
            }
        }
    }

    #[test]
    fn dates_keep_order_and_numbers_keep_shape() {
        let mut m = mocker(Lang::Ru, "", &[]);
        let (a, b) = (m.mock(Kind::Date, "03.07.1981"), m.mock(Kind::Date, "11.05.2019"));
        assert!(dates(&a)[0].date < dates(&b)[0].date);
        let shape = |s: &str| {
            s.chars()
                .map(|c| {
                    if c.is_ascii_digit() {
                        '0'
                    } else if c.is_alphabetic() {
                        'A'
                    } else {
                        c
                    }
                })
                .collect::<String>()
        };
        for (k, s) in [
            (Kind::Account, "BY86AKBB30120000751930000000"),
            (Kind::Phone, "+375 29 614-73-05"),
            (Kind::DocNumber, "HB 2847561"),
        ] {
            assert_eq!(shape(&m.mock(k, s)), shape(s));
        }
    }

    #[test]
    fn different_originals_never_share_a_mock() {
        let check = |lang: Lang, document: &str, kind: Kind, list: &[String]| {
            for seed in 0..5 {
                let mut m = Mocker::new(lang, seed, document);
                m.stays_visible(document);
                m.learn(&list.iter().map(|s| (kind, s.clone())).collect::<Vec<_>>());
                let mocks: BTreeSet<String> = list.iter().map(|s| m.mock(kind, s).to_lowercase()).collect();
                assert_eq!(mocks.len(), list.len(), "{kind:?} {mocks:?}");
                if kind == Kind::Number {
                    assert!(!mocks.contains("7") && !mocks.contains("4"), "visible: {mocks:?}");
                }
            }
        };
        let numbers: Vec<String> = (1..=60).map(|n| n.to_string()).collect();
        check(Lang::Ru, "по пункту 7 в 4 экземплярах", Kind::Number, &numbers);
        let words = |s: &str, f: &str| s.split(' ').map(|w| f.replace('_', w)).collect::<Vec<_>>();
        let list =
            "Альфа Бета Гамма Дельта Сигма Омега Лямбда Каппа Тета Йота Эпсилон Дзета Омикрон Ипсилон Кси Тау Ро Мю";
        check(Lang::Ru, "", Kind::Org, &words(list, "ООО «_»"));
        let jobs = "директор бухгалтер повар слесарь врач юрист инженер токарь маляр водитель сторож электрик плотник \
                    столяр механик кассир агроном ветеринар учитель";
        check(Lang::Ru, "", Kind::Position, &jobs.split_whitespace().map(str::to_string).collect::<Vec<_>>());
        let men =
            "Иван Борис Вадим Глеб Егор Кирилл Лев Максим Марк Олег Пётр Роман Руслан Семён Степан Тарас Фёдор Артём";
        check(Lang::Ru, "", Kind::Person, &words(men, "_"));
    }

    #[test]
    fn forms_with_a_short_u_are_one_surname() {
        let mut m = mocker(Lang::Be, "", &[]);
        let (a, b) = (m.mock(Kind::Person, "Кавалёў Ігар"), m.mock(Kind::Person, "Кавалёвым"));
        let a = a.split(' ').next().unwrap().trim_end_matches('ў').to_string();
        assert!(b.starts_with(&a), "{a} {b}");
    }

    #[test]
    fn one_date_in_words_and_in_digits_has_one_mock_and_far_dates_move_apart() {
        for (lang, words, digits) in [
            (Lang::Ru, "двадцать шестого апреля две тысячи двадцать четвёртого года", "26.04.2024"),
            (Lang::Ru, "семнадцатого августа тысяча девятьсот восемьдесят четвёртого года", "17.08.1984"),
            (Lang::Be, "дваццаць шостага красавіка дзве тысячы дваццаць чацвёртага года", "26.04.2024"),
            (Lang::Uk, "двадцять шостого квітня дві тисячі двадцять четвертого року", "26.04.2024"),
            (Lang::En, "the twenty-sixth of April two thousand and twenty-four", "26.04.2024"),
            (Lang::It, "ventisei aprile duemilaventiquattro", "26.04.2024"),
        ] {
            assert_eq!(date_in_words(words), Some(dates(digits)[0].date), "{words}");
            let mut m = mocker(lang, "", &[(Kind::Date, words), (Kind::Date, digits)]);
            let (a, b) = (m.mock(Kind::Date, words), m.mock(Kind::Date, digits));
            assert_eq!(dates(&a)[0].date, dates(&b)[0].date, "{a} {b}");
        }
        let list = ["17.08.1984", "11.05.2009", "01.01.2023", "31.12.2023"].map(|d| (Kind::Date, d));
        let mut m = mocker(Lang::Ru, "", &list);
        let day = |s: &str| dates(s)[0].date.number().unwrap();
        let shifts: Vec<i64> = list.iter().map(|(k, d)| day(&m.mock(*k, d)) - day(d)).collect();
        assert!(shifts[2] == shifts[3] && shifts[0] != shifts[2] && shifts[1] != shifts[2], "{shifts:?}");
    }

    #[test]
    fn invented_addresses_do_not_occur_in_the_document() {
        let text = "Образец: https://example.org/1, contact1@example.org";
        let mut m = mocker(Lang::Ru, text, &[]);
        let (a, b) = (m.mock(Kind::Url, "https://example.org/1"), m.mock(Kind::Email, "contact1@example.org"));
        assert!(!a.contains("example.org") && !b.contains("example.org"), "{a} {b}");
    }
}
