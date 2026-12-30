//! Picks plausible replacements.
//!
//! Names change word by word: the stem comes from a dictionary of the same declension, and the case ending
//! is carried over from the original. So «Ковалёвой» → «Орловой», and «Ковалёв» → «Орлов». The words are natural ones of
//! the same sort: an adjective for an adjective, a town for a town. The translator model must read a normal text.

use crate::lang::year_word;
use crate::lang::{Date, Lang, date_in_words, dates, distance, is_cyrillic, like_case, plain_date, skeleton};
use crate::rules::{Kind, numerals, written_dates};
use crate::sound;
use crate::xml::splice;
use regex::Regex;
use sha2::{Digest, Sha256};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;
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
    /// -ый / -ая that is not -ский: «Садовая», «Старый»
    Quality,
    /// Towns: -ск, other consonants, -ь, -а, plural, -о (not declined)
    TownSk,
    TownHard,
    TownSoft,
    TownA,
    TownPlural,
    TownO,
    LatinTown,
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
богдан остап назар рустам руслан тимур марат ринат ильдар эльдар захар егор макар мирон арсений савелий родион \
ростислав святослав вениамин альберт денис данила захар мацвей мірон лукаш казімір матвій захар лук'ян мирослав";
const FEMALE: &str = "александра алина алла анастасия анна валентина валерия вера вероника виктория галина дарья диана \
евгения екатерина елена елизавета жанна зинаида инна ирина карина кристина ксения лариса лидия лилия людмила маргарита \
марина мария надежда наталья наталия нина оксана олеся ольга полина раиса регина светлана софия софья снежана тамара \
татьяна юлия яна ярослава аляксандра аліна ала анастасія ганна валянціна валерыя вераніка вікторыя галіна дар'я \
яўгенія кацярына алена лізавета жана інна ірына карына крысціна ксенія ларыса лідзія людміла маргарыта марына марыя \
надзея наталля ніна аксана алеся вольга паліна раіса рэгіна святлана сафія таццяна юлія олександра аліна алла \
анастасія ганна валентина валерія віра вероніка вікторія дарія діана євгенія катерина олена єлизавета зінаїда інна \
ірина карина христина ксенія лариса лідія лілія людмила маргарита марина марія надія наталія ніна оксана олеся \
раїса світлана соломія софія тетяна юлія яна тамара зоя инга кира римма антонина клавдия алевтина фаина эльвира \
ульяна арина варвара таисия нелли милана ядвіга тамара ульяна варвара антаніна зоя уляна орина мар'яна роксолана \
мирослава варвара антоніна";

pub(crate) fn known_name(word: &str) -> Option<(bool, &'static str)> {
    let w = word.to_lowercase().replace('ё', "е");
    match known_names(word) {
        (Some(m), Some(f)) => Some(if f.replace('ё', "е") == w { (false, f) } else { (true, m) }),
        (Some(m), None) => Some((true, m)),
        (None, Some(f)) => Some((false, f)),
        _ => None,
    }
}

/// The man's and the woman's name this word may be a form of: «Валерии» is both.
pub(crate) fn known_names(word: &str) -> (Option<&'static str>, Option<&'static str>) {
    let w = word.to_lowercase().replace('ё', "е");
    let fits = |n: &str| {
        let n = n.replace('ё', "е");
        if w == n {
            return true;
        }
        let base = name_stem(&n);
        // «Павел» → «Павла»: a fleeting vowel.
        let fugitive = base.strip_suffix("ел").map(|b| format!("{b}л"));
        let tail = w.strip_prefix(base).or_else(|| fugitive.as_deref().and_then(|f| w.strip_prefix(f)));
        tail.is_some_and(|t| t.chars().count() <= 2 && t.chars().all(|c| "аяоеуюыиіїйємьў".contains(c)))
    };
    let pick = |list: &'static str| list.split_whitespace().find(|n| fits(n));
    (pick(MALE), pick(FEMALE))
}

/// What stays the same in all cases: «Елен» of «Елена», but «Никола» of «Николай».
fn name_stem(name: &str) -> &str {
    if name.ends_with("ай") {
        name.trim_end_matches('й')
    } else {
        name.trim_end_matches(['а', 'я', 'й', 'ь', 'о'])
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
        let base_len = name_stem(name).chars().count();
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
    cut(Class::Adjective, &["ськ", "цьк", "зьк", "ск", "цк", "зк"], &adjective)
        // «Бондаренкові» has nothing to do with -ов.
        .or_else(|| cut(Class::Ko, &["енк", "анк", "ейк", "энк"], &["ові"]))
        .or_else(|| cut(Class::Ov, &["ов", "ев", "ёв", "ав", "яв", "аў", "оў", "еў", "ёў"], &possessive))
        .or_else(|| cut(Class::In, &["ин", "ын", "ін", "їн"], &possessive))
        .or_else(|| cut(Class::Ko, &["енк", "анк", "ейк", "энк"], &["о", "а", "у", "ом"]))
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

/// Roots for names made of two when the lists below are over.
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

fn pool(class: Class, lang: Lang) -> Vec<String> {
    let words = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    match (class, lang) {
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
        (Class::Adjective, Lang::Be) => words(
            "сакалоўск вішнеўск дуброўск бярозаўск каменск бароўск альхоўск палянск калінаўск рудніцк астроўск яворск \
             высоцк макаўск ліпніцк савіцк крыніцк гарэцк ясенеўск лугаўск завадск марозаўск зялінск тапольск",
        ),
        (Class::Adjective, Lang::Uk) => words(
            "соколовськ вишневськ дубровськ березовськ каменськ боровськ ольховськ полянськ калиновськ рудницьк \
             островськ яворськ висоцьк маковськ липницьк савицьк криницьк горецьк ясеневськ луговськ заводськ морозовськ \
             зелінськ топольськ",
        ),
        (Class::Adjective, _) => words(
            "соколовск вишневск дубровск березовск каменск боровск ольховск полянск калиновск рудницк островск яворск \
             высоцк маковск липницк савицк крыницк горецк ясеневск луговск заводск морозовск зелинск топольск",
        ),
        (Class::Ov, Lang::Be) => words(
            "арлов громав цітов фралов гусев камаров драздов жукав крылав назарав суворав ушаков чарнов абрамав савельев \
             макарав філатав зайцав бяляев шчарбаков логінав трафімав панфілав харытонав яфімав біруков рагожав селіванав \
             карпав лявонав анісімав еўсеев баранав капылов тарасав",
        ),
        (Class::Ov, Lang::Uk) => words(
            "орлов громов тітов фролов гусєв комаров дроздов жуков крилов назаров суворов ушаков чернов абрамов савельєв \
             макаров філатов зайцев бєляєв щербаков логінов трофімов панфілов харитонов єфімов бірюков селіванов карпов \
             леонов анісімов баранов копилов тарасов",
        ),
        (Class::Ov, _) => words(
            "орлов громов титов фролов гусев комаров дроздов жуков крылов назаров суворов ушаков чернов абрамов савельев \
             макаров филатов зайцев беляев щербаков логинов трофимов панфилов харитонов ефимов бирюков рогожев селиванов \
             карпов леонов анисимов евсеев баранов копылов тарасов",
        ),
        (Class::In, Lang::Be) => words(
            "нікіцін лапін фамін калінін варонін барадзін сарокін дзёмін шчукін шышкін рабінін мішын грышын зімін \
             кузьмін цялегін малінін асокін куліцын аксюцін даўгушын яшын",
        ),
        (Class::In, Lang::Uk) => words(
            "нікітін лапін фомін калінін воронін бородін сорокін дьомін щукін шишкін рябінін мішин гришин зімін кузьмін \
             телегін малінін осокін куліцин аксютін довгушин яшин",
        ),
        (Class::In, _) => words(
            "никитин лапин фомин калинин воронин бородин сорокин демин щукин шишкин рябинин мишин гришин зимин кузьмин \
             телегин малинин осокин кулицын аксютин долгушин яшин",
        ),
        (Class::Ko, Lang::Be) => words(
            "цімашэнк марчанк бандарэнк кавалэнк шаўчэнк ганчарэнк паўленк краўчанк ткачэнк лысенк юрчанк васіленк \
             назаранк захаранк даніленк піліпенк",
        ),
        (Class::Ko, Lang::Uk) => words(
            "тимошенк марченк бондаренк коваленк шевченк гончаренк павленк кравченк ткаченк лисенк юрченк василенк \
             назаренк захаренк даниленк пилипенк",
        ),
        (Class::Ko, _) => words(
            "тимошенк марченк бондаренк коваленк шевченк гончаренк павленк кравченк ткаченк лысенк юрченк василенк \
             назаренк захаренк даниленк пилипенк",
        ),
        (Class::Hard, Lang::Be) => words(
            "саўчук ткачук бандарчук мельнічук кавальчук раманюк гаўрылюк данілюк краўчук марчук семянюк астапчук \
             ліцвінчук панасюк клімчук дземчук пятрук ігнацюк уласюк стасюк карнейчук якімчук",
        ),
        (Class::Hard, Lang::Uk) => words(
            "савчук ткачук бондарчук мельничук ковальчук романюк гаврилюк данилюк кравчук марчук семенюк остапчук \
             литвинчук панасюк климчук демчук петрук ігнатюк власюк стасюк корнійчук якимчук",
        ),
        (Class::Hard, _) => words(
            "савчук ткачук бондарчук мельничук ковальчук романюк гаврилюк данилюк кравчук марчук семенюк остапчук \
             литвинчук панасюк климчук демчук петрук игнатюк власюк стасюк корнейчук якимчук",
        ),
        (Class::Soft, _) => words("корол мигал москал скрипал журавел кисел ковал шемел рогал гужел стрел"),
        (Class::A, Lang::Be) => words("калін верб бяроз лаз гайд шульг скіб бурд журб слабад крапів груш вярб голуб"),
        (Class::A, _) => words("калин верб берез гайд шульг скиб бурд журб слобод крапив груш голуб дубин"),
        (Class::Plural, _) => words("савич вербич липич дубич соснич раевич"),
        (Class::Quality, Lang::Be) => {
            words("садов лугов кветкав сонечн берагав рабінав палев азёрн рачн цяніст альхов яблынев каштанав кляновы")
        }
        (Class::Quality, Lang::Uk) => words(
            "садов лугов квітков сонячн берегов горобинов кленов польов озерн річков тінист вільхов яблунев каштанов",
        ),
        (Class::Quality, _) => words(
            "садов лугов цветочн солнечн берегов рябинов кленов полев озёрн речн тенист ольхов яблонев каштанов сиренев",
        ),
        (Class::TownSk, Lang::Be) => {
            words("азёрск зеленагорск лясногорск прыморск дубраўск светлагорск краснагорск каменск сасноўск лугаўск")
        }
        (Class::TownSk, Lang::Uk) => {
            words("озерськ зеленогірськ лісогірськ приморськ дубровськ світлогірськ сосновськ каменськ борівськ")
        }
        (Class::TownSk, _) => {
            words("озерск зеленогорск лесногорск приморск дубровск светлогорск красногорск каменск сосновск луговск")
        }
        (Class::TownHard, Lang::Be) => words("зеленаград святлаград краснабор вышгарад міргарад наваград старабор"),
        (Class::TownHard, Lang::Uk) => words("зеленоград світлоград краснобор вишгород миргород новоград старобор"),
        (Class::TownHard, _) => words("зеленоград светлоград краснобор вышгород миргород новоград старобор"),
        (Class::TownSoft, Lang::Be) => words("соснапал златапал краснапал азёрнапал ліпапал вышгапал"),
        (Class::TownSoft, _) => words("соснопол златопол краснопол озернопол липопол вышгопол"),
        (Class::TownA, Lang::Be) => words("сасноўк дубраўк альхоўк грабаўк малінаўк каменк калінаўк вішнёўк"),
        (Class::TownA, Lang::Uk) => words("соснівк дубравк вільхівк березівк малинівк каменк калинівк вишнівк"),
        (Class::TownA, _) => words("сосновк дубравк ольховк грабовк малиновк каменк калиновк вишневк"),
        (Class::TownPlural, Lang::Be) => words("дубровіч ліпавіч ясяніч альшаніч гаравіч журавіч"),
        (Class::TownPlural, Lang::Uk) => words("дубрович липович ясенич вільшанич горович берестович"),
        (Class::TownPlural, _) => words("дубрович липович ясенич ольшанич горович журович"),
        (Class::TownO, Lang::Uk) => words("соснове вільхове вишневе лісове каштанове березове"),
        (Class::TownO, _) => words("сосново ольхово вишнево лесково березино марьино"),
        (Class::LatinTown, Lang::It) => words(
            "Montefiore Castelverde Roccabianca Borgosano Villachiara Pontenuovo Collalto Serravento Fontespina Valmarina",
        ),
        (Class::LatinTown, _) => pool(Class::LatinWord, lang),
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
    }
}

/// Words for a document with more names than the dictionary has.
fn made_of_two(class: Class, lang: Lang) -> Vec<String> {
    let end = match class {
        Class::LatinGivenM | Class::LatinGivenF | Class::LatinWord | Class::LatinTown => {
            let list = pool(Class::LatinWord, lang);
            return list.iter().flat_map(|a| list.iter().map(move |b| format!("{a}{}", b.to_lowercase()))).collect();
        }
        Class::PatronymicM => "ович",
        Class::PatronymicF => "овн",
        Class::NameJ => "е",
        Class::NameYa => "и",
        Class::NameA | Class::A => "ог",
        Class::Adjective | Class::TownSk => "овск",
        Class::Quality => "н",
        Class::TownA => "овк",
        Class::TownSoft => "опол",
        Class::TownPlural | Class::Plural => "ич",
        Class::TownO => "ово",
        Class::Ov => "ов",
        Class::In => "ин",
        Class::Ko => "енк",
        _ => "ук",
    };
    let bare = |r: &str| r.trim_end_matches('ь').to_string();
    let pairs = ROOTS.iter().flat_map(|a| ROOTS.iter().map(move |b| (a, b))).filter(|(a, b)| a != b);
    pairs.map(|(a, b)| spell(&format!("{}о{}{end}", bare(a), bare(b)), lang)).collect()
}

/// The roots are written in Russian; here they are converted to the letters of the target language.
fn spell(word: &str, lang: Lang) -> String {
    match lang {
        Lang::Be => word.replace("овск", "оўск").replace('и', "і").replace("ере", "ера"),
        Lang::Uk => word.replace("овск", "овськ").replace("ин", "ін").replace("ракит", "ракіт"),
        _ => word.to_string(),
    }
}

/// Where a word stands: it decides what sort of a word replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Person,
    Town,
    Street,
    Firm,
}

/// An adjective in the name of a place or an institution: «Садовая», «Полесского», «Зарічний».
fn adjective(word: &str) -> Option<(Class, String, String)> {
    const SURE: [&str; 38] = [
        "ыми", "ими", "ого", "его", "ому", "ему", "ага", "яга", "аму", "яму", "ая", "яя", "ую", "юю", "ое", "ее", "ае",
        "яе", "ый", "ий", "ій", "ые", "ие", "ыя", "ія", "ых", "их", "іх", "ым", "им", "ім", "ої", "ою", "ой", "ай",
        "аю", "ом", "ы",
    ];
    let w = word.to_lowercase();
    let (class, stem, ending) = split(&w, false);
    if class == Class::Adjective {
        return Some((class, stem, ending));
    }
    let ending = SURE.iter().find(|e| w.ends_with(**e))?;
    let stem = w.strip_suffix(ending)?;
    // «Горького», «Чехова ой»: -ы, -ой, -ом are endings of nouns too, so the stem must look like a quality.
    let doubtful = ["ой", "ою", "ай", "аю", "ом", "ым", "им", "ім", "ы", "ої"].contains(ending);
    let quality = stem.ends_with(['н', 'в']) && !stem.ends_with("ин") && !stem.ends_with("ін");
    (stem.chars().count() >= 3 && (!doubtful || quality && *ending != "ом" && *ending != "ым"))
        .then(|| (Class::Quality, stem.to_string(), (*ending).to_string()))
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
ул улица улице вул вуліца вуліцы вулиця вулиці пос дер аг смт гор город города городе місто міста місті горада горадзе деревня деревни вёска вёскі посёлок поселок село обл р-н пр проспект праспект пер переулок пл площадь плошча площа бул бульвар ш шоссе наб мкр \
д дом буд корп кв оф г м город горад місто via viale piazza corso largo vicolo street st road rd avenue ave lane \
drive close court square way place flat apt suite unit terrace quay";

pub(crate) fn keeps(word: &str) -> bool {
    static ALL: LazyLock<HashSet<&str>> = LazyLock::new(|| KEEP.split_whitespace().collect());
    ALL.contains(word.to_lowercase().as_str())
}

/// Titles and particles stay in a name. "Lane" and «Город» are surnames there and no parts of an address.
/// `whole`: the hidden place. With a number it has an address inside, and the words of the address stay.
pub(crate) fn keeps_in_name(word: &str, whole: &str) -> bool {
    if whole.contains(|c: char| c.is_ascii_digit()) {
        return keeps(word);
    }
    let low = word.to_lowercase();
    let part = word.chars().count() <= 3 && !["суд", "дом", "way"].contains(&low.as_str()) || low == "della";
    keeps(word) && (part || word.starts_with(char::is_lowercase) || is_title(word))
}

/// "Lane", "Court": kinds of streets, which are names too: "12 Court Lane", "Lane Logistics Ltd".
fn is_street_kind(word: &str) -> bool {
    const LIST: &str = " lane close court square way place street road avenue drive terrace quay piazza via viale corso \
        largo vicolo ул улица улице вул вуліца вуліцы вулиця вулиці ";
    LIST.contains(&format!(" {} ", word.to_lowercase()))
}

/// The words of an address that are its name though they are words of addresses: «ул. Город», "Court Lane".
fn named_by_kind(parts: &[&str]) -> Vec<usize> {
    let word = |i: usize| parts.get(i).copied().filter(|p| p.starts_with(char::is_alphabetic));
    let mut out = Vec::new();
    for i in 0..parts.len() {
        let next = (i + 1..parts.len()).find(|n| word(*n).is_some());
        let (Some(a), Some(b)) = (word(i), next.and_then(word)) else { continue };
        let near = parts[i + 1..next.unwrap_or(i + 1)].concat();
        if !matches!(near.as_str(), " " | "\u{a0}" | ". " | ".") || !keeps(a) || !keeps(b) {
            continue;
        }
        let first = a.chars().any(is_cyrillic)
            || ["via", "viale", "piazza", "corso", "largo", "vicolo"].contains(&a.to_lowercase().as_str());
        let named = |w: &str| w.starts_with(char::is_uppercase) && w.chars().count() > 2;
        match (first, is_street_kind(a), is_street_kind(b)) {
            (true, true, _) if named(b) => out.extend(next),
            (false, _, true) if named(a) && !["flat", "apt", "suite", "unit"].contains(&a.to_lowercase().as_str()) => {
                out.push(i)
            }
            _ => {}
        }
    }
    out
}

/// «Пан», "Ms.": a word before a name that says nothing about the person.
pub(crate) fn is_title(word: &str) -> bool {
    const TITLES: &str = " гр гражданин гражданина гражданину гражданином гражданке гражданка гражданки гражданку \
        гражданкой громадянин громадянина громадянину громадянка громадянки громадянці грамадзянін грамадзяніна \
        грамадзянка грамадзянкі citizen cittadino cittadina пан пана пані господин господина госпожа mr mrs ms miss dr \
        sir sig sigra signor signora signore dott avv ing prof ";
    TITLES.contains(&format!(" {} ", word.to_lowercase()))
}

/// Words that may stay when a person hides a place: titles, prepositions and words of forms. «Город» with a capital
/// letter may be a surname.
pub(crate) fn stays(word: &str) -> bool {
    const SMALL: &str = " в во на у о об от до из з із зі к ко с со по за при под пад під и й і та да а in on at to by for con per su г м д п ";
    let named =
        word.starts_with(char::is_uppercase) && (word.contains(char::is_lowercase) || word.chars().count() == 1);
    is_title(word)
        || !named && (word.chars().count() > 1 && keeps(word) || SMALL.contains(&format!(" {} ", word.to_lowercase())))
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
    /// In which language a stem was met: a paper in two languages names the same people twice.
    tongues: BTreeMap<String, Lang>,
    /// Long runs of digits and the letters of a series → what they became: one certificate has one number.
    runs: BTreeMap<String, String>,
    initials: BTreeMap<char, char>,
    used: BTreeSet<String>,
    used_skeletons: BTreeSet<String>,
    /// Consonants of the words of the document that begin with a capital letter.
    name_skeletons: BTreeSet<String>,
    mock_skeletons: BTreeSet<String>,
    /// Number of a mock → its original: two originals must not share it.
    numbers: BTreeMap<String, String>,
    /// Numbers that are hidden, whole, and the runs of digits in them: no mock may show one of them anywhere.
    real: BTreeSet<String>,
    real_runs: BTreeSet<String>,
    /// Numbers that stay visible in the document: a short mock must differ from them.
    visible: BTreeSet<String>,
    /// Dates that stay visible: a mock must not be taken for one of them.
    open_dates: BTreeSet<Date>,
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
        let name_skeletons = document
            .split(|c: char| !c.is_alphabetic())
            .filter(|w| w.chars().count() > 2 && w.starts_with(char::is_uppercase))
            .flat_map(|w| [skeleton(w), skeleton(&split(w, false).1)])
            .filter(|s| s.chars().count() >= 4)
            .collect();
        Self {
            lang,
            rng,
            seed,
            days,
            done: BTreeMap::new(),
            stems: BTreeMap::new(),
            classes: BTreeMap::new(),
            tongues: BTreeMap::new(),
            runs: BTreeMap::new(),
            initials: BTreeMap::new(),
            used: BTreeSet::new(),
            used_skeletons,
            name_skeletons,
            mock_skeletons: BTreeSet::new(),
            real: BTreeSet::new(),
            real_runs: BTreeSet::new(),
            numbers: BTreeMap::new(),
            visible: BTreeSet::new(),
            open_dates: BTreeSet::new(),
            groups: Vec::new(),
            document: document.to_lowercase(),
            taken,
            counter: 0,
        }
    }

    /// The language of the text that is hidden next.
    pub fn speaks(&mut self, lang: Lang) {
        self.lang = lang;
    }

    /// The mock of the same name met in another language, spelled in this one: «Кулік» and «Кулик» are one man, so
    /// they become «Семянюк» and «Семенюк».
    fn twin(&self, stem: &str, class: Class) -> Option<String> {
        let other = |k: &&String| self.tongues.get(*k).is_some_and(|l| *l != self.lang) && sound::akin(k, stem);
        Some(self.spelled_here(&self.stems[self.stems.keys().find(other)?], class))
    }

    /// The mock of a stem as this language writes it. It must sound like the first one, or a translation could not tell
    /// that both are one; without such a word the first spelling stays.
    fn spelled_here(&self, mock: &str, class: Class) -> String {
        let own = pool(class, self.lang).into_iter().find(|w| sound::akin(w, mock));
        own.unwrap_or_else(|| mock.to_string())
    }

    /// Puts the digits and letters that the same number got elsewhere: «1-ГР № 0527318» and «I-ГР № 0527318».
    fn same_runs(&mut self, original: &str, mock: String) -> String {
        let (from, to) = (alnum_runs(original), alnum_runs(&mock));
        let shapes = from.iter().zip(&to).all(|(a, b)| original[a.clone()].len() == mock[b.clone()].len());
        if from.len() != to.len() || !shapes {
            return mock;
        }
        let long = |t: &str| t.len() >= 5 && t.chars().all(|c| c.is_ascii_digit());
        let known = from.iter().any(|a| long(&original[a.clone()]) && self.runs.contains_key(&original[a.clone()]));
        let mut out = String::new();
        let mut end = 0;
        for (a, b) in from.iter().zip(&to) {
            let (real, new) = (&original[a.clone()], &mock[b.clone()]);
            out.push_str(&mock[end..b.start]);
            end = b.end;
            let letters = real.chars().count() >= 2 && real.chars().all(char::is_uppercase);
            let new = self.runs.get(real).filter(|_| known && (letters || long(real))).map_or(new, String::as_str);
            out.push_str(new);
        }
        out.push_str(&mock[end..]);
        out
    }

    fn remember_runs(&mut self, original: &str, mock: &str) {
        let (from, to) = (alnum_runs(original), alnum_runs(mock));
        if from.len() == to.len() && from.iter().any(|r| r.len() >= 5) {
            for (a, b) in from.into_iter().zip(to) {
                self.runs.entry(original[a].to_string()).or_insert_with(|| mock[b].to_string());
            }
        }
    }

    /// The text around the hidden places.
    pub fn stays_visible(&mut self, text: &str) {
        self.visible.extend(number_groups(text));
        self.open_dates.extend(dates(text).into_iter().map(|d| d.date).chain(date_in_words(text)));
    }

    /// Dates far from each other move apart: a period that is easy to guess must not give away a birth date.
    /// The gap between groups is much longer than any shift, so the order of dates is kept.
    fn learn_dates(&mut self, surfaces: &[(Kind, String)]) {
        const GAP: i64 = 5 * 365;
        let of = |s: &str| date_in_words(s).into_iter().chain(dates(s).into_iter().map(|d| d.date)).collect::<Vec<_>>();
        let mut days: Vec<i64> = surfaces
            .iter()
            .filter(|(k, _)| matches!(k, Kind::Date | Kind::Birth))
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

    /// Whether the mock holds a hidden number: at first any run of its digits counts, then long ones, then whole numbers.
    fn shows_real(&self, kind: Kind, mock: &str, attempt: usize, most: usize) -> bool {
        let least = if attempt < most / 3 { 2 } else { 3 };
        let run = attempt < 2 * most / 3
            && has_own_numbers(kind)
            && digit_runs(mock).any(|n| n.len() >= least && self.real_runs.contains(n));
        run || self.is_real(kind, mock)
    }

    /// Whether a whole number of the mock is hidden somewhere in the document.
    pub fn is_real(&self, kind: Kind, mock: &str) -> bool {
        whole_numbers(kind, mock).any(|n| self.real.contains(&n))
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
        self.learn_in(surfaces, &[]);
    }

    /// The same with the language of each surface.
    pub fn learn_in(&mut self, surfaces: &[(Kind, String)], langs: &[Lang]) {
        self.learn_dates(surfaces);
        for (kind, s) in surfaces {
            self.real.extend(whole_numbers(*kind, s));
            self.real_runs.extend(digit_runs(s).map(str::to_string));
        }
        for (i, (kind, s)) in surfaces.iter().enumerate() {
            self.lang = langs.get(i).copied().unwrap_or(self.lang);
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
                Kind::City => self.proper(original, Sort::Town),
                Kind::Other
                    if crate::rules::is_login(original)
                        || !original.contains(char::is_whitespace)
                            && original.contains(|c: char| c.is_ascii_digit()) =>
                {
                    self.login(original)
                }
                Kind::Other => self.every_word(original),
                Kind::Address => {
                    let words = self.proper(original, Sort::Street);
                    self.digits(&words, false)
                }
                Kind::Org => self.org(original),
                Kind::Position => self.position(original),
                Kind::Date | Kind::Birth => self.date(original),
                Kind::Amount | Kind::Number => {
                    if original.chars().any(|c| c.is_ascii_digit()) {
                        let longer = if bare && attempt >= 60 { format!("{original}1") } else { original.to_string() };
                        self.digits(&longer, false)
                    } else {
                        self.written_number(original)
                    }
                }
                Kind::Account | Kind::DocNumber => {
                    let new = self.digits(original, true);
                    self.same_runs(original, new)
                }
                Kind::Phone => self.digits(original, true),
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
            // The digits of an address change more than once and may come back: the house must not stay by chance.
            let same = kind == Kind::Address
                && number_groups(&mock)
                    .iter()
                    .zip(&number_groups(original))
                    .any(|(m, o)| m == o && !o.starts_with('0'));
            let clear = clear && !same;
            // «5491, 4014» → «4014, 1009» would show a real number. In a long table of sums short runs repeat in any
            // case, so they are avoided only as long as there is a choice.
            let clear = clear && !self.shows_real(kind, &mock, attempt, if numeric { 300 } else { 20 });
            // Two ways to write one date have one mock.
            let date = matches!(kind, Kind::Date | Kind::Birth) && !dates(&mock).is_empty();
            if mock != original && clear && (is_wordy(kind) || self.used.insert(mock.clone()) || date) {
                unique = true;
                break;
            }
        }
        // Nothing plausible came out: a plain numbered key hides the data just as well and is found again.
        // An address keeps its invented street even when a house number repeats: the street tells them apart.
        let shown = self.is_real(kind, &mock);
        if mock == original || mock.trim().is_empty() || shown || !unique && !is_wordy(kind) && kind != Kind::Address {
            return self.key(kind, original);
        }
        if numeric {
            if kind == Kind::Address {
                let pairs: Vec<_> = number_groups(&mock).into_iter().zip(number_groups(original)).collect();
                self.numbers.extend(pairs);
            } else {
                self.numbers.insert(solid(&mock), solid(original));
                if matches!(kind, Kind::Account | Kind::DocNumber) {
                    self.remember_runs(original, &mock);
                }
            }
        }
        self.done.insert(key, mock.clone());
        mock
    }

    fn fresh(&mut self, class: Class, avoid: &str) -> String {
        let list = pool(class, self.lang);
        let start = self.rng.below(list.len());
        let order: Vec<&String> = list.iter().cycle().skip(start).take(list.len()).collect();
        let begin = |w: &str| w.to_lowercase().chars().take(4).collect::<String>();
        // One letter apart, two names could be taken for each other in another alphabet.
        let near = |w: &str| {
            let s = skeleton(w);
            self.mock_skeletons.iter().any(|m| distance(m, &s) <= 1)
        };
        let begins: BTreeSet<String> = self.used.iter().map(|u| begin(u)).collect();
        let ok = |w: &String, strict: bool| {
            // The cheapest question first: thousands of words are asked when the dictionary is over.
            if strict && begins.contains(&begin(w)) {
                return false;
            }
            let l = w.to_lowercase();
            l != avoid.to_lowercase()
                && !self.used.contains(&l)
                && !self.taken.range(l.clone()..).next().is_some_and(|t| t.starts_with(&l))
                && (!strict || !self.used_skeletons.contains(&skeleton(w)) && !near(w))
        };
        // The rule by which a translation is searched: such a word of the document would be taken for the mock.
        let like_real = |w: &str| {
            let s = skeleton(w);
            let same_start = |n: &&String| n.chars().next() == s.chars().next();
            self.used_skeletons.contains(&s)
                || self.name_skeletons.iter().filter(same_start).any(|n| n.starts_with(&s) || distance(n, &s) <= 1)
        };
        let made = OnceCell::new();
        let pairs = || made.get_or_init(|| made_of_two(class, self.lang));
        // «Дмитрий» → «Даниил» would leave the initial of the real name in «Д. Мельников».
        let first = |w: &str| w.to_lowercase().chars().next();
        let word = order
            .iter()
            .find(|w| ok(w, true) && !like_real(w) && first(w) != first(avoid))
            .or_else(|| order.iter().find(|w| ok(w, true) && !like_real(w)))
            .map(|w| (*w).clone())
            .or_else(|| pairs().iter().find(|w| ok(w, true) && !like_real(w)).cloned())
            .or_else(|| order.iter().find(|w| ok(w, true)).map(|w| (*w).clone()))
            .or_else(|| pairs().iter().find(|w| ok(w, false) && !like_real(w)).cloned())
            .or_else(|| order.iter().find(|w| ok(w, false)).map(|w| (*w).clone()))
            // The dictionary is over: two people must never share a mock, so the word is made of two roots.
            .or_else(|| pairs().iter().find(|w| ok(w, false)).cloned())
            .unwrap_or_else(|| list[start].clone());
        self.mock_skeletons.insert(skeleton(&word));
        self.used.insert(word.to_lowercase());
        self.used_skeletons.insert(skeleton(&word));
        word
    }

    fn word(&mut self, word: &str, given: bool, latin_class: Class, sort: Sort) -> String {
        if !word.chars().any(is_cyrillic) {
            let key = word.to_lowercase();
            if !self.stems.contains_key(&key) {
                let m = self.fresh(latin_class, word);
                self.stems.insert(key.clone(), m);
            }
            return like_case_latin(word, &self.stems[&key]);
        }
        let quality = if sort == Sort::Person { None } else { adjective(word) };
        let sure = quality.is_some();
        let (guess, mut stem, mut ending) = quality.unwrap_or_else(|| split(word, given));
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
        if !sure && let Some(c) = self.classes.get(&stem) {
            class = *c;
        }
        // «вул. Соборності», «ул. Революции»: a notion, not a person.
        let notion = ["ості", "ости", "асці", "ции", "ції", "цыі"].iter().any(|e| lower.ends_with(e));
        if sort == Sort::Street && notion {
            class = Class::A;
            ending = if self.lang == Lang::Uk { "и" } else { "ы" }.to_string();
        }
        // «Чернівці»: a town in the plural.
        if sort == Sort::Town && ["вці", "вцы", "вцах", "вцях"].iter().any(|e| lower.ends_with(e)) {
            class = Class::Plural;
        }
        class = match (sort, class) {
            (Sort::Town, Class::Ov | Class::In | Class::Ko | Class::Hard) if sure || !lower.ends_with('о') => {
                if stem.ends_with("ск") || stem.ends_with("цк") || stem.ends_with("ськ") || stem.ends_with("цьк")
                {
                    Class::TownSk
                } else {
                    Class::TownHard
                }
            }
            // «Минска» looks like a short adjective.
            (Sort::Town, Class::Adjective)
                if ["", "а", "у", "ом", "е"].contains(&ending.as_str()) && !lower.ends_with("ська") =>
            {
                Class::TownSk
            }
            (Sort::Town, Class::Ov | Class::In | Class::Ko | Class::Hard) => {
                stem.clone_from(&lower);
                ending.clear();
                Class::TownO
            }
            (Sort::Town, Class::Soft) => Class::TownSoft,
            (Sort::Town, Class::A) => Class::TownA,
            (Sort::Town, Class::Plural) => Class::TownPlural,
            // «ул. Горького» → «ул. Соколовского», «ул. Победы» → «ул. Калины».
            (Sort::Street, Class::Quality) if ending == "ого" || ending == "его" => Class::Adjective,
            (Sort::Street, Class::Plural) => Class::A,
            (_, c) => c,
        };
        if !self.stems.contains_key(&stem) {
            let m = self.twin(&stem, class).unwrap_or_else(|| self.fresh(class, &stem));
            self.used.insert(m.to_lowercase());
            self.stems.insert(stem.clone(), m);
            self.tongues.insert(stem.clone(), self.lang);
        }
        let mut mock_stem = self.stems[&stem].clone();
        // «вул. Качана» and «ул. Качана»: the name is the same, its mock may be spelled in two ways.
        let here = self.tongues.get(&stem).is_none_or(|l| *l == self.lang);
        if !here && matches!(sort, Sort::Town | Sort::Street) {
            mock_stem = self.spelled_here(&mock_stem, class);
        }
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
            // All letters are taken: another person may have the same one, but never the letter itself.
            .or_else(|| letters.iter().copied().cycle().skip(start).take(letters.len()).find(|l| *l != c))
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
            // «Д. Иванов»: a capital letter alone is an initial and not the «д.» of an address.
            let initial = count == 1 && piece.starts_with(char::is_uppercase);
            if !piece.chars().next().is_some_and(char::is_alphabetic) || keeps_in_name(piece, original) && !initial {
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
            let mock = self.word(piece, given, class, Sort::Person);
            // One person's initials must match their new name.
            if given || first_latin {
                let (a, b) = (piece.chars().next(), mock.chars().next());
                if let (Some(a), Some(b)) = (a, b)
                    && a != b
                {
                    self.initials.entry(a).or_insert(b);
                }
            }
            out.push_str(&mock);
            index += 1;
        }
        out
    }

    /// A login of the same shape without any part of the original.
    fn login(&mut self, original: &str) -> String {
        const FIRST: [&str; 8] = ["river", "maple", "sunny", "garden", "forest", "meadow", "harbor", "copper"];
        let word = FIRST[self.rng.below(FIRST.len())];
        let at = if original.starts_with('@') { "@" } else { "" };
        format!("{at}{word}{}", 1000 + self.rng.below(9000))
    }

    /// A person has asked to hide exactly these words. A misread name has no capital letter to tell it by, so every word
    /// and number changes; only prepositions and words of forms stay. The original comes back when a part of it would
    /// stay, and then the place gets a numbered key.
    fn every_word(&mut self, original: &str) -> String {
        let parts = pieces(original);
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        let mut out = Vec::new();
        for (i, piece) in parts.iter().enumerate() {
            let code =
                i > 0 && digit(parts[i - 1].chars().last()) || digit(parts.get(i + 1).and_then(|p| p.chars().next()));
            out.push(if !piece.starts_with(char::is_alphabetic) {
                self.digits(piece, false)
            } else if stays(piece) {
                (*piece).to_string()
            } else if code || piece.chars().count() == 1 {
                piece.chars().map(|c| self.other_letter(c)).collect()
            } else {
                self.word(piece, false, Class::LatinWord, Sort::Person)
            });
        }
        let number = |t: &str| t.split(|c: char| !c.is_ascii_digit()).map(str::to_string).collect::<Vec<_>>();
        let kept = parts.iter().zip(&out).any(|(old, new)| {
            if old.starts_with(char::is_alphabetic) {
                !stays(old) && old.to_lowercase() == new.to_lowercase()
            } else {
                number(old).iter().zip(&number(new)).any(|(a, b)| !a.is_empty() && a == b)
            }
        });
        if kept { original.to_string() } else { out.concat() }
    }

    fn other_letter(&mut self, c: char) -> char {
        let upper = c.to_uppercase().next().unwrap_or(c);
        let new = self.initial(upper);
        if c.is_lowercase() { new.to_lowercase().next().unwrap_or(new) } else { new }
    }

    /// Cities, streets, other names: words with a capital letter change.
    fn proper(&mut self, original: &str, sort: Sort) -> String {
        const TOWNS: &str =
            " г гор город города городе м місто міста місті горад горада аг пос дер деревня вёска п с село смт ";
        let latin = if sort == Sort::Town { Class::LatinTown } else { Class::LatinWord };
        let mut sort = sort;
        let mut out = String::new();
        let mut changed = false;
        let parts = pieces(original);
        let by_kind = if matches!(sort, Sort::Person | Sort::Firm) { Vec::new() } else { named_by_kind(&parts) };
        for (i, piece) in parts.iter().enumerate() {
            let upper = piece.chars().next().is_some_and(char::is_uppercase);
            // «г. Минск, ул. Садовая»: the label before a word says what it is.
            if sort != Sort::Person && sort != Sort::Firm && keeps(piece) && !upper {
                let town = TOWNS.contains(&format!(" {} ", piece.to_lowercase()));
                sort = if town { Sort::Town } else { Sort::Street };
            }
            // Letters right next to digits are a code ("BS1 6QT"), not a word.
            let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
            let code =
                i > 0 && digit(parts[i - 1].chars().last()) || digit(parts.get(i + 1).and_then(|p| p.chars().next()));
            if upper && code {
                out.push_str(&self.digits(piece, true));
                changed = true;
            } else if upper && piece.chars().count() > 1 && (!keeps(piece) || by_kind.contains(&i)) {
                out.push_str(&self.word(piece, false, latin, sort));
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
                        self.word(piece, false, latin, sort)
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
        let single = name_words(original).iter().filter(|w| !keeps(w)).count() == 1;
        if latin && single && legal_form(original).is_empty() {
            return self.proper(original, if self.lang == Lang::It { Sort::Town } else { Sort::Firm });
        }
        if !latin && !single && !name_words(original).iter().any(|w| keeps(w) || adjective(w).is_some()) {
            return like_case_latin_or_same(original, &self.org_name());
        }
        if latin {
            // Only the legal form at the very end stays; everything before it is replaced whole.
            let tail = legal_form(original);
            let head = &original[..original.len() - tail.len()];
            let first = name_words(head).first().is_some_and(|w| !keeps(w) || !tail.is_empty() && is_street_kind(w));
            if first {
                return format!("{}{tail}", like_case_latin_or_same(head, &self.org_name()));
            }
        }
        self.proper(original, Sort::Firm)
    }

    fn proper_or_keep(&mut self, text: &str) -> String {
        if text.chars().any(char::is_alphabetic) { self.proper(text, Sort::Firm) } else { text.to_string() }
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
        if names || text.chars().any(|c| c.is_ascii_digit()) {
            self.proper(text, Sort::Person)
        } else {
            text.to_string()
        }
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
        let days = group.map_or(self.days, |(_, shift)| *shift);
        // A visible date must not be taken for the mock.
        (0..40)
            .map(|i| date.shift(days + i * days.signum()))
            .find(|d| !self.open_dates.contains(d))
            .unwrap_or(date.shift(days))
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
        // «IT60 X054…», and not «H 6473 3200 4928618».
        let start = original.as_bytes().get(..4).unwrap_or_default();
        let iban = original.len() > 14
            && start.iter().take(2).all(u8::is_ascii_uppercase)
            && start.iter().skip(2).all(u8::is_ascii_digit);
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
                let country = iban && i < 2;
                if letters && c.is_ascii_uppercase() && !country {
                    let list: Vec<char> = "ABCEHKMPTX".chars().filter(|l| *l != c).collect();
                    out.push(list[self.rng.below(list.len())]);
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

/// Runs of digits and runs of letters: «I-ГР № 0527318» has three.
fn alnum_runs(text: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut last = None;
    for (i, c) in text.char_indices() {
        let sort = c.is_alphanumeric().then_some(c.is_ascii_digit());
        match out.last_mut() {
            Some(r) if sort.is_some() && sort == last => r.end = i + c.len_utf8(),
            _ if sort.is_some() => out.push(i..i + c.len_utf8()),
            _ => {}
        }
        last = sort;
    }
    out
}

/// Letters and digits only.
fn solid(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_uppercase).collect()
}

/// Years and days of dates repeat by their nature, and addresses on the internet are numbered by us.
fn has_own_numbers(kind: Kind) -> bool {
    !matches!(kind, Kind::Date | Kind::Birth | Kind::Email | Kind::Url)
}

fn digit_runs(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty())
}

/// The numbers of a value from three digits on: «1 250,00» is one number, an address has several.
fn whole_numbers(kind: Kind, text: &str) -> impl Iterator<Item = String> {
    let one = matches!(kind, Kind::Amount | Kind::Number | Kind::Account | Kind::DocNumber | Kind::Phone);
    let list: Vec<String> = if !has_own_numbers(kind) {
        vec![]
    } else if one {
        vec![text.chars().filter(char::is_ascii_digit).collect()]
    } else {
        digit_runs(text).map(str::to_string).collect()
    };
    list.into_iter().filter(|n| n.len() > 2)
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

/// A line of capitals keeps its capitals.
fn like_case_latin_or_same(sample: &str, name: &str) -> String {
    let shouting = sample.chars().filter(|c| c.is_alphabetic()).count() > 3 && !sample.contains(char::is_lowercase);
    if shouting { name.to_uppercase() } else { name.to_string() }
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
        ("ы", Lang::Ru) if velar => "и".to_string(),
        // Belarusian hushing consonants are hard: «Берастовічы», but «Дубкі».
        ("ы", Lang::Be) if "гкх".contains(last) => "і".to_string(),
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

    /// "Lane" and «Город» are words of addresses and surnames: a person with such a name gets a stand-in.
    #[test]
    fn a_surname_that_is_a_word_of_addresses_changes() {
        for (name, gone) in
            [("J. R. Lane", "Lane"), ("В. Р. Город", "Город"), ("PLACE", "PLACE"), ("Mr Court", "Court")]
        {
            let mock = Mocker::new(Lang::Ru, 7, name).person(name);
            assert!(!mock.contains(gone), "{name}: {mock}");
        }
        assert!(Mocker::new(Lang::En, 7, "Mr Dean").person("Mr Dean").starts_with("Mr "));
    }

    /// Both halves of a Belarusian and Russian paper show one invented town, each in its own spelling.
    /// A translator who writes «Новгород» of the document must not be understood as «Новоград».
    #[test]
    fn a_new_name_does_not_resemble_a_word_of_the_document() {
        let text = "Брест, Новгород, Миргорода, Зеленоград, Светлогорск, Вышгород, Краснобров, Старобин";
        for seed in 0..200 {
            let mut m = Mocker::new(Lang::Ru, seed, text);
            m.learn(&[(Kind::City, "Брест".to_string())]);
            let mock = m.mock(Kind::City, "Брест");
            let s = skeleton(&mock);
            for word in text.split(", ").skip(1) {
                assert!(distance(&s, &skeleton(&split(word, false).1)) > 1, "seed {seed}: «{mock}» and «{word}»");
            }
        }
    }

    #[test]
    fn every_invented_town_has_a_twin_that_sounds_like_it() {
        for class in [Class::TownSk, Class::TownHard, Class::TownSoft, Class::TownA, Class::TownPlural] {
            let (be, ru) = (pool(class, Lang::Be), pool(class, Lang::Ru));
            for (a, b) in [(&be, &ru), (&ru, &be)] {
                let alone: Vec<&String> = a.iter().filter(|x| !b.iter().any(|y| sound::akin(x, y))).collect();
                assert!(alone.is_empty(), "{alone:?}");
            }
        }
    }

    #[test]
    fn a_name_in_ay_has_a_whole_stand_in() {
        for (word, ending) in [("Николай", "й"), ("Николая", "я"), ("Николаем", "ем"), ("Мікалаю", "ю")]
        {
            let (class, stem, got) = split(word, true);
            assert_eq!((class, got.as_str()), (Class::NameJ, ending), "{word}");
            assert!(stem.ends_with("ла"), "{word}: {stem}");
        }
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
                        "BIRTH" => Kind::Birth,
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

    /// Ordinary words and words of addresses are names as well: no kind of data may carry one into the stand-in.
    #[test]
    fn no_stand_in_keeps_a_name_that_is_a_word() {
        let latin = ["Lane", "Court", "Place", "Price", "March", "Marzo", "Way"];
        let cyrillic = ["Липень", "Май", "Город", "Суд", "Ліпень", "Цвет"];
        let forms: [(Kind, &[&str], &[&str]); 7] = [
            (
                Kind::Person,
                &["{}", "J. R. {}", "Mr {}", "John {}", "{U}"],
                &["{}", "В. Р. {}", "{} Игорь Сергеевич", "{U}"],
            ),
            (Kind::Org, &["{} Ltd", "{} Logistics Ltd", "The {} Company"], &["ООО «{}»", "«{} Плюс»"]),
            (Kind::Address, &["12 {} Road", "Flat 3, 12 {} Street", "{} Lane, 7"], &["ул. {}, 12", "вул. {}, 7-3"]),
            (Kind::Other, &["{l}4310"], &[]),
            (Kind::Email, &["{l}@mail.example", "j.{l}@mail.example"], &[]),
            (Kind::Url, &["www.{l}.example"], &[]),
            (Kind::Position, &["{} manager"], &["{} директор"]),
        ];
        let mut kept = Vec::new();
        for (kind, west, east) in forms {
            for (words, list) in [(&latin[..], west), (&cyrillic[..], east)] {
                for (w, form) in words.iter().flat_map(|w| list.iter().map(move |f| (w, f))) {
                    let small = w.to_lowercase();
                    let value = form.replace("{U}", &w.to_uppercase()).replace("{l}", &small).replace("{}", w);
                    for seed in 0..5 {
                        let lang = if w.is_ascii() { Lang::En } else { Lang::Ru };
                        let mock = Mocker::new(lang, seed, &value).mock(kind, &value);
                        let own = value.to_lowercase().matches(&small).count();
                        // "Lane Lane": the kind of the street stays, its name does not.
                        if mock.to_lowercase().matches(&small).count() >= own.max(1) {
                            kept.push(format!("{kind:?} {value} → {mock}"));
                        }
                    }
                }
            }
        }
        assert!(kept.is_empty(), "{}", kept.join("\n"));
    }

    #[test]
    fn the_house_never_keeps_its_number() {
        for (lang, address) in [
            (Lang::En, "29 Larch Avenue"),
            (Lang::En, "Unit 6, Fernbank Trading Estate"),
            (Lang::It, "via Roma 14, int. 3"),
            (Lang::Ru, "ул. Полевая, 8-23"),
        ] {
            for seed in 0..300 {
                let mock = Mocker::new(lang, seed, "").mock(Kind::Address, address);
                let pairs = number_groups(&mock).into_iter().zip(number_groups(address));
                assert!(pairs.clone().count() > 0 && pairs.clone().all(|(m, o)| m != o), "{address} -> {mock}");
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
