//! Who stands after a role: «Судья Липень», «Начальник отдела Май», "Judge Price", «Директор | Мороз». There a word
//! with a capital letter in the first case may be a surname, though every list calls it an ordinary one, so it is at
//! least a question. What goes on after a role is another case, a place of work, an abbreviation, a verb or a date.

use super::evidence::{Fit, fit, goes_on_after_role, is_in_first_case, is_listed_surname, is_short_name, is_work};
use super::judge::{abstract_shape, is_common, is_dictionary, is_institution, is_national};
use super::labels::{Label, Labels, is_english, is_surname};
use super::{is_capitalised, is_cyrillic, words};
use crate::docx::Paragraph;
use crate::rules::{self, overlaps};
use regex::Regex;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::LazyLock;

fn re(rule: &str) -> Regex {
    Regex::new(rule).expect("valid rule")
}

/// Roles of a person in the first case. "Head", "Principal" and "Major" are other words too often.
static ROLE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?ix)(?:^|[^\p{L}-])(?P<role>(?:
        судья|суддя|суддзя|адв[ао]кат|нотар[иі]ус|натарыус|секретарь|секретар|сакратар|директор|дырэктар
        |рект[оа]р|рэктар|декан|дэкан|врач|лікар|урач|прокурор|пракурор|следователь|слідчий|следчы|юрист|юрыст
        |председатель|старшыня|голова|глава|начальник|начальнік|заведующ(?:ий|ая)|загадчы(?:к|ца)|завідувач(?:ка)?
        |бухгалтер|бухгалтар|инспектор|інспектар|інспектор|инженер|інженер|інжынер|механик|механік|эксперт|експерт
        |переводчи(?:к|ца)|перакладчы(?:к|ца)|перекладач(?:ка)?|учитель(?:ница)?|вчитель(?:ка)?|настаўні(?:к|ца)
        |заместитель|зам\.|заступник|намеснік|руководитель|керівник|кіраўнік|управляющий|керуючий|президент|прэзідэнт
        |профессор|прафесар|професор|доцент|дацэнт|капитан|капітан|(?:под|пад|під)?(?:полковник|палкоўнік)|майор|маёр
        |лейтенант|лейтэнант|сержант|сяржант|водитель|водій|вадзіцель|воспитатель|выхавальнік|вихователь
        |кассир|касір|менеджер|менеджэр|специалист|спецыяліст|спеціаліст|фельдшер|фельчар|медсестра|методист|метадыст
        |психолог|псіхолаг|экономист|эканаміст|економіст|администратор|адміністратар|адміністратор|кладовщик
        |кладаўшчык|комірник|техник|тэхнік|технік|оценщик|ацэншчык|оцінювач|помощник|памочнік|помічник|ассистент
        |асістэнт|асистент|тренер|трэнер|преподаватель|выкладчык|викладач|дознаватель|министр|міністр
        |ист(?:ец|ица)|позивач(?:ка)?|пазоўнік|ответчи(?:к|ца)|відповідач(?:ка)?|адказчы(?:к|ца)|заявитель(?:ница)?
        |заявни(?:к|ця)|заяўнік|представитель(?:ница)?|представни(?:к|ця)|прадстаўнік|должник|боржник|взыскатель|стягувач
        |свидетель(?:ница)?|свідок|сведка|продавец|продавець|прадавец|покупатель(?:ница)?|покупець|пакупнік
        |получатель(?:ница)?|отримувач|атрымальнік|работник|працівник|работнік|студент(?:ка)?|студэнт(?:ка)?
        |учащ(?:ийся|аяся)|обучающ(?:ийся|аяся)|учен(?:ик|ица)|учень|учениця|вучань|пациент(?:ка)?|пацієнт(?:ка)?
        |пацыент(?:ка)?|депутат|дэпутат|ответственн(?:ый|ая)|відповідальн(?:ий|а)|адказны|член\x20комиссии
        |judge|advocate|attorney|lawyer|barrister|solicitor|notary|secretary|director|doctor|prosecutor|manager
        |chairman|chairwoman|president|professor|captain|sergeant|constable|inspector|engineer|accountant|registrar
        |headmaster|headmistress|headteacher|teacher|coroner|magistrate|supervisor|surgeon
        |giudice|avvocat[oa]|notaio|segretari[oa]|direttore|direttrice|dottore|dottoressa|medico|procuratore|presidente
        |responsabile|cancelliere|sindaco|professore|professoressa|insegnante|ingegnere|ragioniere|geometra|capitano
        |maresciallo|perito|rettore|preside|amministratore|amministratrice|curatore
        )(?:-[\p{L}]+)?)(?:[^\p{L}-]|$)")
});

/// The first case of the months of five languages.
fn is_month(word: &str) -> bool {
    const LIST: &str = " январь февраль март апрель май июнь июль август сентябрь октябрь ноябрь декабрь \
        студзень люты сакавік красавік травень чэрвень ліпень жнівень верасень кастрычнік лістапад снежань \
        січень лютий березень квітень червень липень серпень вересень жовтень листопад грудень \
        january february march april may june july august september october november december \
        gennaio febbraio marzo aprile maggio giugno luglio agosto settembre ottobre novembre dicembre ";
    LIST.contains(&format!(" {} ", word.to_lowercase()))
}

/// The first case in spite of the ending «-ей», «-ой», «-ай», which most words after a role have in the second one.
fn is_noun_in_y(word: &str) -> bool {
    const LIST: &str = " май соловей воробей муравей ручей улей репей злодей лицей музей клей герой рой бой покой прибой \
        край рай чай сарай урожай случай обычай каравай попугай трамвай горностай гай салавей верабей ручай абычай \
        ураджай выпадак звычай горобей лиходій водограй ";
    LIST.contains(&format!(" {} ", word.to_lowercase()))
}

/// Nouns of three letters, which in capitals look like «ТЭЦ».
fn is_short_noun(word: &str) -> bool {
    const LIST: &str = " лев дуб кот жук рак бык сом мак лук мох лис бес бог вол кит бик сир мед мёд ніж ліс дощ бич грач крот ёж еж уж лес сад дом мир сон сыр \
        хан цар дед дзед дід син сын нос лоб рот зуб кіт віл бор луг гай чиж гусь рысь ";
    LIST.contains(&format!(" {} ", word.to_lowercase()))
}

/// "LUPO", "LEE": three or four letters that can be spoken. "NASA" too, and it is only a question.
fn is_short_latin(word: &str) -> bool {
    const LIST: &str = " ceo cfo coo cto usa uae vat asl usl tar inps iva pec ue eu it hr pr qa ";
    let low = word.to_lowercase();
    !is_cyrillic(word)
        && low.len() > 2
        && low.contains(['a', 'e', 'i', 'o', 'u', 'y'])
        && !LIST.contains(&format!(" {low} "))
}

/// "THE ATTORNEY MAY": the sentence goes on, though the line ends here. "JUDGE MAY" is a person.
fn the_role(before: &str) -> bool {
    static THE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\bthe\s+\p{L}+\s*$"));
    THE.is_match(before)
}

/// Words that a title of a post goes on with, though they are in the first case or have no cases.
fn is_part_of_title(word: &str) -> bool {
    const LIST: &str = " лечащий лечебный главный старший младший участковый участковы дежурный частный ведущий первый второй \
        генеральный генеральны генеральний галоўны головний старшы старший вядучы провідний прыватны приватний \
        general public special deputy assistant associate assessor advocate finance sales marketing human resources state law \
        operations board office national regional executive managing commercial technical medical legal services service \
        support project projects programme program product quality health safety and or of for the in at on to is was has \
        with by from as not who shall will may can must than then he she it his her its emeritus elect surgeon physician \
        branch banks staff field case press training estates grants pool court house \
        generale generali speciale sanitario sanitaria amministrativo amministrativa commerciale tecnico tecnica didattico \
        didattica artistico artistica scientifico vendite acquisti lavori esecutivo esecutiva responsabile capo vicario \
        comunale provinciale regionale nazionale legale curante chirurgo competente aggiunto aggiunta onorario unico \
        delegato delegata pro tempore del della dello dei degli delle dell di da e ed il la lo le i gli in al alla con per \
        che non ha dirigente istruttore relatore estensore penale civile tributario unico unica fiscale ospedaliero \
        ufficio reparto settore servizio centro magazzino laboratorio stazione garage assemblea fattura timbro originale \
        approval bureau cashier centre center contract invoice original payroll personnel site stamp station stores \
        temporary treasurer warehouse laboratory driver clerk section act \
        хирург хірург терапевт стажер стажёр педиатр педіатр акушер академик бакалавр магистр кандидат наставник \
        клуб бюро офис офіс концерн холдинг банк роддом лично как или если его она они без под при про над нас вас \
        наш ваш все так это который ";
    LIST.contains(&format!(" {} ", word.to_lowercase()))
}

/// Small words of a title between the role and the surname, and the words after which no surname in the first case can
/// stand: «по», «в», "of".
fn is_link(word: &str) -> bool {
    const LIST: &str = " по па по з с со у в во на и і й та да при для за от ад від из із до об аб про к of for the and in at \
        on to a an by di del della dello dei degli delle dell e ed per il la lo le al alla da con ";
    LIST.contains(&format!(" {} ", word.to_lowercase()))
}

/// Whether nothing but the end of the line or a mark follows.
fn closes(rest: &str) -> bool {
    let rest = rest.trim_start_matches([' ', '\u{a0}', '\t']);
    rest.is_empty() || rest.starts_with(|c: char| !c.is_alphanumeric())
}

/// Many of something: «Складов», «Работників», «Заводаў».
fn is_plural(low: &str) -> bool {
    ["ов", "ев", "ёв", "ів", "їв", "аў", "оў", "еў", "ёў"].iter().any(|e| low.ends_with(e))
}

/// «ДИРЕКТОР ФЛЕЙТА» or «ДИРЕКТОР ЗАВОДА»: the ending does not tell. A place of work without the ending is known by its
/// shape or by a list, and other words are asked about.
fn may_be_woman_noun(low: &str) -> bool {
    static PLACE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?:завод|цех|склад|парк|двор|дом|совет|савет|фонд|фонду|рынок|рынк|фронт|пункт|пост|порт|флот|полк|округ|сектор|сектар|корпус|проект|праект|об[ъ'’]?ект|архив|архів|трест|тэатр|клуб|банк|офис|офіс|магазин|магазін|ресторан|рэстаран|склеп|сад|стан|станц|лагер|участк|рудник|карьер|кар'ер|питомник|заповедник|вокзал|вакзал|гараж|бассейн|басейн|санатори|санаторі|колледж|каледж|техникум|тэхнікум|ств|ци|ні|ни)$",
        )
    });
    low.strip_suffix(['а', 'я']).is_some_and(|s| {
        s.chars().count() > 2 && !PLACE.is_match(s) && !is_work(s) && !is_institution(s) && !is_common(s)
    }) && !is_common(low)
}

/// By what or whom: «Отделом», «складом», «цехам».
fn is_tool(low: &str) -> bool {
    ["ом", "ем", "ём", "ам", "ям", "єм"].iter().any(|e| low.ends_with(e))
}

/// Whether this word after a role may be a surname in the first case.
fn may_be_surname(text: &str, r: &Range<usize>) -> bool {
    let word = &text[r.clone()];
    let low = word.to_lowercase().replace('ё', "е");
    let rest = &text[r.end..];
    let capitals = !word.contains(char::is_lowercase);
    if is_work(word) {
        return false;
    }
    // "May 2024", «Май 5»: a date.
    if is_month(word) {
        return !rest.trim_start().starts_with(|c: char| c.is_ascii_digit()) && !goes_on_after_role(word)
            || goes_on_after_role(word) && closes(rest) && !the_role(&text[..r.start]);
    }
    let listed = word.split('-').any(|w| is_listed_surname(w, true));
    let kind = fit(word);
    if kind < Fit::Label || kind == Fit::Label && !closes(rest) || goes_on_after_role(word) || is_part_of_title(word) {
        return false;
    }
    if rest.trim_start().starts_with(':') || rules::legal_form(&text[r.start..]).is_some_and(|f| f.start == 0) {
        return false;
    }
    if listed {
        return true;
    }
    if is_institution(word) || abstract_shape(word) {
        return false;
    }
    if capitals && is_short_name(word) && !is_short_noun(word) && !is_short_latin(word) {
        return false;
    }
    if !is_cyrillic(word) {
        // The dictionaries have no word that people are called by.
        let two = word.len() == 2 && !capitals && closes(rest);
        return (word.len() > 2 || two) && (is_surname(word) || !is_english(word) && !is_dictionary(word));
    }
    if is_national(word) && !closes(rest) {
        return false;
    }
    static ACTION: LazyLock<Regex> =
        LazyLock::new(|| re(r"^\p{L}{2,}(?:[иаея]ть|[аі]ць|[иаяуы]ла?ся|[иаяеуы]ться|ться|цца)$"));
    static SHAPE: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?:тельн|ическ|иальн|ональн|ационн|ированн|ічн|альн)(?:ый|ий|ы|ая)$|(?:ость|асць|ість)$|(?:ск|цк)(?:ое|ае|е)$",
        )
    });
    let first = is_in_first_case(word) && !low.ends_with('ю')
        || is_noun_in_y(word)
        || capitals && closes(rest) && may_be_woman_noun(&low);
    // «ДИРЕКТОР ОПЛАЧИВАЕТ», «СУДДЯ ВСТАНОВИВ»: in capitals only the ending tells what somebody does.
    static VERB: LazyLock<Regex> = LazyLock::new(|| re(r"(?:[еиую]т|[иаяы]в|[иаяеы]л|но)$"));
    static QUALITY: LazyLock<Regex> = LazyLock::new(|| re(r"(?:[сц]кий|[сц]ький|[сц]кі|ный|ний|ны)$"));
    let does = capitals && !closes(rest) && VERB.is_match(&low);
    let ordinary = (is_plural(&low) || is_tool(&low) || QUALITY.is_match(&low)) && is_common(word);
    let some = low.chars().count() > 2;
    first && some && !does && !ordinary && !low.ends_with("ием") && !ACTION.is_match(&low) && !SHAPE.is_match(&low)
}

/// What the scan after a role has come to.
enum End {
    /// Here a surname may stand.
    Name(Range<usize>),
    /// The text ends with the role and its department: the surname may stand in the next cell.
    Open,
    Other,
}

/// Goes from the role over its department: «Начальник [отдела кадров] Липень», «Директор [школы № 5] Май».
fn scan(text: &str, from: usize, public: &[Range<usize>]) -> End {
    static GAP: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)^(?:[\s\u{a0}_:/|–—(\[)\]]|-[\s\u{a0}]|(?:подпись|подпіс|підпис|signature|signed|firma|м\. ?п\.)[\s\u{a0}]*[)\]/]|(?:dott|sig|ing|avv|prof|dr)\.(?:[ \u{a0}]?(?:ssa|ra)\b)?)*",
        )
    });
    static PLACE: LazyLock<Regex> = LazyLock::new(|| {
        re(r"^(?:(?:№|N|No\.?|n\.)[ \u{a0}]?\d[\d/-]*|«[^»\n]{1,80}»|“[^”\n]{1,80}”|\x22[^\x22\n]{1,80}\x22)")
    });
    let (mut at, mut linked, mut department) = (from, false, false);
    for step in 0..9 {
        let gap = GAP.find(&text[at..]).map_or(0, |m| m.end());
        // A new line is a new thought once a department has begun, unless one word stands there.
        let broken = text[at..at + gap].contains('\n');
        // «Получатель / Recipient»: the same word in another language.
        if text[at..at + gap].contains("/ ") {
            return End::Other;
        }
        at += gap;
        if at == text.len() {
            return End::Open;
        }
        if broken {
            let line = text[at..].lines().next().unwrap_or("").trim_matches(|c: char| !c.is_alphanumeric());
            if words(line).len() != 1 {
                return End::Other;
            }
        }
        if let Some(m) = PLACE.find(&text[at..]) {
            (at, linked, department) = (at + m.end(), false, true);
            continue;
        }
        let Some(w) = words(&text[at..]).into_iter().next().filter(|w| w.start == 0) else { return End::Other };
        let w = at..at + w.end;
        let word = &text[w.clone()];
        let open = public.iter().any(|p| overlaps(p, &w));
        let cyrillic = is_cyrillic(word);
        if is_capitalised(word) && !linked && !open && may_be_surname(text, &w) {
            return End::Name(w);
        }
        // What stands between must belong to the role: another case, a place of work, a small word.
        let small = word.starts_with(char::is_lowercase);
        let low = word.to_lowercase();
        let abbreviation = !small && !word.contains(char::is_lowercase) && is_short_name(word);
        let goes_on = if cyrillic {
            is_link(word)
                || open
                || abbreviation
                || !is_in_first_case(word) && !low.ends_with("ет") && (small || is_common(word) || !is_noun_in_y(word))
                || is_work(word)
                || is_plural(&low)
                || small && is_tool(&low)
                || low.ends_with("ием")
                || is_institution(word)
        } else {
            // "Head of the finance department", «della scuola media»: only behind a small word.
            is_link(word) && (step > 0 || low != "the" && low != "and" && low != "to")
                || department && (small || is_english(word) || is_dictionary(word) || is_common(word))
                || is_part_of_title(word) && !small
                || abbreviation
                || open
        };
        if !goes_on {
            return End::Other;
        }
        linked = is_link(word) && !["и", "і", "and", "e"].contains(&low.as_str());
        department = true;
        at = w.end;
    }
    End::Other
}

fn ends(text: &str) -> Vec<(Range<usize>, End)> {
    let mut out = Vec::new();
    let mut at = 0;
    let public: Vec<Range<usize>> = rules::public(text).into_iter().map(|p| p.range).chain(rules::laws(text)).collect();
    while let Some(role) = ROLE.captures_at(text, at).and_then(|c| c.name("role")) {
        // "Power of Attorney" is a paper.
        if !text[..role.start()].trim_end().to_lowercase().ends_with(" of") {
            out.push((role.range(), scan(text, role.end(), &public)));
        }
        // The sign that ends this role may stand before the next one.
        at = role.end();
    }
    out
}

/// The only word of a cell or a line: «Липень», «/Липень/», «______ Липень».
fn only_word(text: &str) -> Option<Range<usize>> {
    let [w] = &words(text)[..] else { return None };
    let odd = |c: char| c.is_alphanumeric();
    (!text[..w.start].contains(odd) && !text[w.end..].contains(odd)).then(|| w.clone())
}

/// Every place where a surname may stand after a role, or in the cell or the line beside one.
pub(super) fn surnames(ps: &[Paragraph], labels: &Labels) -> Vec<(usize, Range<usize>)> {
    let mut out = Vec::new();
    // Paragraphs that are a role and nothing more: «Генеральный директор», «Начальник отдела кадров».
    let mut roles = vec![false; ps.len()];
    for (i, p) in ps.iter().enumerate() {
        for (role, end) in ends(&p.text) {
            match end {
                End::Name(r) => out.push((i, r)),
                End::Open => {
                    let before = &p.text[..role.start];
                    roles[i] |=
                        words(before).len() <= 3 && !before.contains(['.', ':', ';', '\n']) && !labels.is_label(i);
                }
                End::Other => {}
            }
        }
    }
    // Lines of blanks between the role and the name are the place of a signature.
    static BLANK: LazyLock<Regex> = LazyLock::new(|| {
        re(
            r"(?i)^[\s\u{a0}_./()\[\]–—-]*(?:(?:личная )?подпись|подпіс|підпис|signature|firma|м\. ?п\.)?[\s\u{a0}_./()\[\]–—-]*$",
        )
    });
    let mut rows: BTreeMap<(&str, usize, usize), Vec<usize>> = BTreeMap::new();
    let mut lines: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, p) in ps.iter().enumerate().filter(|(_, p)| !BLANK.is_match(&p.text)) {
        match p.cell {
            Some(c) => rows.entry((&p.part, c.table, c.row)).or_default().push(i),
            None => lines.entry(&p.part).or_default().push(i),
        }
    }
    let named = |i: usize| {
        let text = ps[i].text.as_str();
        let free = !labels.is_label(i) && labels.of(i) != Some(Label::Neutral);
        only_word(text).filter(|w| {
            let word = &text[w.clone()];
            free && is_capitalised(word)
                && (fit(word) == Fit::Good || is_month(word) || is_surname(word))
                && may_be_surname(text, w)
        })
    };
    let sure = |word: &str| is_month(word) || is_listed_surname(word, true);
    for (list, table) in rows.values().map(|l| (l, true)).chain(lines.values().map(|l| (l, false))) {
        for pair in list.windows(2) {
            if roles[pair[0]] {
                out.extend(named(pair[1]).map(|w| (pair[1], w)));
            }
            // «Липень | директор». A line before a role is a heading more often than a name.
            if roles[pair[1]] {
                let w = named(pair[0]).filter(|w| table || sure(&ps[pair[0]].text[w.clone()]));
                out.extend(w.map(|w| (pair[0], w)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::detect::{Detection, FindError, Finder, detect};
    use crate::docx::{Cell, Paragraph};
    use crate::rules::{Kind, overlaps};

    struct Silent;
    impl Finder for Silent {
        fn find(&mut self, _: &str) -> Result<Vec<(Kind, String)>, FindError> {
            Ok(vec![])
        }
    }

    /// Lines; «a | b» is a row of a table.
    fn paper(lines: &[&str]) -> (Vec<Paragraph>, Detection) {
        let mut ps = Vec::new();
        for (row, line) in lines.iter().enumerate() {
            let table = line.contains(" | ");
            for (column, text) in line.split(" | ").enumerate() {
                ps.push(Paragraph {
                    part: "d".into(),
                    text: text.into(),
                    in_table: table,
                    page_break_before: false,
                    segments: vec![],
                    pictures: vec![],
                    comb: false,
                    cell: table.then_some(Cell { table: 1, row: row + 1, column: column + 1 }),
                });
            }
        }
        let d = detect(&ps, &mut Silent, |_, _| ());
        (ps, d)
    }

    /// Whether the last place of the word is hidden or asked about.
    fn seen(lines: &[&str], word: &str) -> bool {
        let (ps, d) = paper(lines);
        let (i, at) = ps.iter().enumerate().rev().find_map(|(i, p)| Some((i, p.text.rfind(word)?))).unwrap();
        let r = at..at + word.len();
        d.findings[i].iter().any(|f| f.kind.hidden_by_default() && overlaps(&f.range, &r))
            || d.doubts.iter().any(|(n, x)| *n == i && overlaps(x, &r))
    }

    #[test]
    fn an_ordinary_word_after_a_role_is_never_silent() {
        let mut silent = Vec::new();
        for (names, places) in [
            (
                "Липень Май Март Август Бланк Приказ Мороз Дуб Лев Кузнец Медведь Соловей Белый Зима",
                &[
                    "Судья {}",
                    "Судья {} огласил решение.",
                    "Директор {}",
                    "Начальник отдела {}",
                    "Начальник отдела кадров {}",
                    "Начальник отдела по работе с клиентами {}",
                    "Директор школы № 5 {}",
                    "Директор ООО «Вектор» {}",
                    "Начальник ОТК {}",
                    "Врач-терапевт {}",
                    "Заместитель директора {}",
                    "Директор (подпись) {}",
                    "Директор ______ /{}/",
                    "Судья: {}",
                    "Судья – {}",
                    "Профессор {}",
                    "Истец {} просит взыскать долг",
                    "Продавец {}",
                    "Студентка {}",
                    "Директор | {}",
                    "Генеральный директор | ______ | {}",
                    "1 | {} | директор | 12",
                ][..],
            ),
            (
                "Ліпень Май Люты Сакавік Загад Мароз Дуб",
                &["Суддзя {}", "Дырэктар {}", "Начальнік аддзела {}", "Дырэктар школы № 3 {}", "Дырэктар | {}"],
            ),
            (
                "Липень Травень Лютий Наказ Мороз Дуб Вовк",
                &["Суддя {}", "Директор {}", "Начальник відділу {}", "Директор школи № 3 {}", "Директор | {}"],
            ),
            (
                "Price March May July Baker Judd",
                &[
                    "Judge {}",
                    "Director {}",
                    "Manager of the finance department {}",
                    "Director of Operations {}",
                    "Company Secretary | {}",
                ],
            ),
            (
                "Marzo Maggio Luglio Lupo Conti Rosso",
                &["Il giudice {}", "Direttore {}", "Direttore della scuola {}", "Direttore | {}"],
            ),
        ] {
            for place in places {
                for name in names.split_whitespace() {
                    let line = place.replace("{}", name);
                    // The word stands in small letters elsewhere too.
                    let small = format!("пункт {} и далее", name.to_lowercase());
                    if !seen(&[&small, &line], name) {
                        silent.push(line.clone());
                    }
                    let (upper, big) = (line.to_uppercase(), name.to_uppercase());
                    if !seen(&[&small, &upper], &big) {
                        silent.push(upper);
                    }
                }
            }
        }
        for lines in [&["Директор", "Липень"][..], &["ДИРЕКТОР", "МАЙ"], &["Липень", "Судья"], &["Директор\nЛипень"]]
        {
            let word = if lines[0] == "ДИРЕКТОР" { "МАЙ" } else { "Липень" };
            if !seen(lines, word) {
                silent.push(lines.join(" / "));
            }
        }
        assert!(silent.is_empty(), "{} silent:\n{}", silent.len(), silent.join("\n"));
    }

    #[test]
    fn what_goes_on_after_a_role_is_no_question() {
        let mut asked = Vec::new();
        for (line, word) in [
            ("Директор Школы", "Школы"),
            ("Директор школы", "школы"),
            ("Директор Департамента", "Департамента"),
            ("НАЧАЛЬНИК ОТДЕЛА", "ОТДЕЛА"),
            ("ДИРЕКТОР ТЭЦ", "ТЭЦ"),
            ("Директор ТЭЦ", "ТЭЦ"),
            ("Директор 12 мая подписал", "мая"),
            ("Директор Май 2024", "Май"),
            ("Директор обязан", "обязан"),
            ("ДИРЕКТОР УТВЕРЖДЕНО", "УТВЕРЖДЕНО"),
            ("Секретарь Судья", "Судья"),
            ("Директор Подпись", "Подпись"),
            ("Получатель / Recipient / Одержувач", "Recipient"),
            ("Покупатель Продавец", "Продавец"),
            ("Директор | Дата", "Дата"),
            ("Директор | Бухгалтер", "Бухгалтер"),
            ("Судья Верховного Суда Республики Беларусь", "Беларусь"),
            ("Дырэктар Школы", "Школы"),
            ("Начальник Відділу", "Відділу"),
            ("THE ATTORNEY MAY SELL THE HOUSE", "MAY"),
            ("ATTORNEY MAY SELL", "MAY"),
            ("DIRECTOR GENERAL", "GENERAL"),
            ("Director July 2024", "July"),
            ("Director of Operations", "Operations"),
            ("Sales Manager Signature", "Signature"),
            ("Direttore Generale", "Generale"),
            ("Il presidente a Marzo", "Marzo"),
            ("Procuratore speciale", "speciale"),
        ] {
            if seen(&[line], word) {
                asked.push(line);
            }
        }
        assert!(asked.is_empty(), "{asked:?}");
        let (_, d) = paper(&["Должность | Месяц | Часы", "Директор | Май | 160", "Инженер | Июнь | 152"]);
        assert!(d.doubts.is_empty(), "{:?}", d.doubts);
    }
}
