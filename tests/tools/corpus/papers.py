"""Papers people bring to a translator most often. Made only when named: python -m corpus.make <folder> passport birth birth2 clearance

Every name, number, town and office is made up, and the passport says that it is a specimen."""
from . import ink
from .docs import seal, sign
from .model import Doc, Gap, Img, P, Page, T, columns


def passport():
    """Label pairs in two languages with one value under each, a photo, and the machine lines at the bottom."""
    def field(ru, en, value):
        return [P(f"{ru} / {en}", size=7, after=0.2), P(value, size=11, bold=True, after=1.6)]
    left = [P("ФОТО / PHOTO", "center", 6, after=38)]
    right = [*field("Тип", "Type", "P"), *field("Номер паспорта", "Passport No.", "[[PASSPORT|ЗР 4082716]]"),
             *field("Фамилия", "Surname", "[[PERSON|ЛУГОВЕЦ]] / [[PERSON|LUHAVETS]]"), *field("Имя", "Given name", "[[PERSON|МАРИНА]] / [[PERSON|MARYNA]]"),
             *field("Гражданство", "Nationality", "ЗАРЕЧЬЕ / ZARECHYE"), *field("Дата рождения", "Date of birth", "[[DATE|07.11.1989]]"),
             *field("Место рождения", "Place of birth", "[[ADDRESS|Г. СОСНОВЕЦ]] / [[ADDRESS|SOSNOVETS]]"), *field("Дата выдачи", "Date of issue", "12.02.2021"),
             *field("Срок действия", "Date of expiry", "12.02.2031"), *field("Орган, выдавший паспорт", "Authority", "ОТДЕЛ ВНУТРЕННИХ ДЕЛ Г. СОСНОВЕЦ")]
    return Doc("passport", "ru", "passport page", [Page([
        P("ПАСПОРТ / PASSPORT", "center", 13, True, after=1), P("ОБРАЗЕЦ / SPECIMEN", "center", 9, after=4), columns(left, right, [46, 72], after=4),
        P("Подпись владельца / Holder's signature {{34|}}", size=8, after=5),
        P("P<XXZLUHAVETS<<MARYNA<<<<<<<<<<<<<<<<<<<<<<<\n4082716<<0XXZ8911072F3102122<<<<<<<<<<<<<<00", size=9, after=0)],
        [Img("photo", ink.portrait(5), 16, 38, 34, 42), sign(401, 0)], 148, 180, (14, 12, 10, 14), "Liberation Sans", border=True)],
        ["Дата выдачи", "Date of issue", "12.02.2031", "ОБРАЗЕЦ"])


def _birth(words):
    title, no, person, born, day, place, book, book_no, parents, father, mother, office, given = words
    return [P(title, "center", 14, True, after=2), P(no, "center", 11, after=4), P(f"{{{{100|~~{person}~~}}}}", "center", 13, after=2), P(f"{born} {{{{70|~~{day}~~}}}}", size=11, after=2),
            P(place, size=11, after=2), P(f"{book} {{{{16|~~{book_no}~~}}}}", size=11, after=4), P(parents, "center", 11, True, after=2), P(father, size=11, after=2), P(mother, size=11, after=4),
            P(office, size=11, after=2), P(given, size=11, after=0)]


RU = ("СВИДЕТЕЛЬСТВО\nО РОЖДЕНИИ", "I-ЗР № [[DOCNUM|0418265]]", "[[PERSON|Вересова Полина Денисовна]]", "родилась", "[[DATE|9 апреля 2016 г.]]", "Место рождения: [[ADDRESS|г. Сосновец, Зареченская область]]",
      "о чём в книге регистрации актов о рождении 12 апреля 2016 г. произведена запись №", "137", "РОДИТЕЛИ", "Отец: [[PERSON|Вересов Денис Игоревич]], гражданин Заречья",
      "Мать: [[PERSON|Вересова Юлия Аркадьевна]], гражданка Заречья", "Место регистрации: отдел загса администрации г. Сосновец", "Дата выдачи {{44|~~12 апреля 2016 г.~~}}")
BE = ("ПАСВЕДЧАННЕ\nАБ НАРАДЖЭННІ", "I-ЗР № [[DOCNUM|0418265]]", "[[PERSON|Верасава Паліна Дзянісаўна]]", "нарадзілася", "[[DATE|9 красавіка 2016 г.]]", "Месца нараджэння: [[ADDRESS|г. Сасновец, Зарэчанская вобласць]]",
      "аб чым у кнізе рэгістрацыі актаў аб нараджэнні 12 красавіка 2016 г. зроблены запіс №", "137", "БАЦЬКІ", "Бацька: [[PERSON|Верасаў Дзяніс Ігаравіч]], грамадзянін Зарэчча",
      "Маці: [[PERSON|Верасава Юлія Аркадзьеўна]], грамадзянка Зарэчча", "Месца рэгістрацыі: аддзел загса адміністрацыі г. Сасновец", "Дата выдачы {{44|~~12 красавіка 2016 г.~~}}")
OFFICE = "ОТДЕЛ ЗАГСА АДМИНИСТРАЦИИ * СОСНОВЕЦ * "


def birth():
    return Doc("birth", "ru", "birth certificate", [Page([*_birth(RU), Gap(8), P("Руководитель органа {{36|}} [[PERSON|Н. В. Калинова]]", size=11, after=0)],
        [sign(402, 0), seal(OFFICE, "ЗАГС", 41, 0, -26, 4, 34)], 210, 200, (16, 18, 12, 22), border=True)],
        ["РОДИТЕЛИ", "Место рождения", "12 апреля 2016 г."])


def birth2():
    """The same certificate with its halves side by side."""
    return Doc("birth2", "be", "birth certificate in two languages", [Page([columns(_birth(BE), _birth(RU), [132, 132], after=6),
        P("Кіраўнік органа / Руководитель органа {{34|}} [[PERSON|Н. В. Калинова]]", "center", 11, after=0)],
        [sign(403, 0), seal(OFFICE, "ЗАГС", 42, 0, -48, -3, 34)], 297, 210, (14, 14, 12, 18), border=True)],
        ["РОДИТЕЛИ", "БАЦЬКІ", "Место рождения"])


def clearance():
    """No criminal record: one language under the other, and a line in the second text only."""
    def part(head, title, body, ends, post):
        return [P(head, "center", 10, True, after=2), P(title, "center", 12, True, after=2), P(body, "justify", 11, indent=10, after=2), *[P(e, size=11, after=2) for e in ends],
                T([[post, "{{34|}}", "[[PERSON|И.С.Дубравин]]"]], [80, 44, 45], border=False, layout=True, size=11)]
    be = part("УПРАЎЛЕННЕ ЎНУТРАНЫХ СПРАЎ ЗАРЭЧАНСКАЙ ВОБЛАСЦІ", "ДАВЕДКА № [[DOCNUM|27/4-1586]]\nаб адсутнасці судзімасці",
              "Выдадзена [[PERSON|Крыніцкаму Паўлу Андрэевічу]], [[DATE|21.06.1984]] года нараджэння, у тым, што па стане на 03.10.2025 звестак аб судзімасці не маецца.", [], "Начальнік аддзела")
    ru = part("УПРАВЛЕНИЕ ВНУТРЕННИХ ДЕЛ ЗАРЕЧЕНСКОЙ ОБЛАСТИ", "СПРАВКА № [[DOCNUM|27/4-1586]]\nоб отсутствии судимости",
              "Выдана [[PERSON|Криницкому Павлу Андреевичу]], [[DATE|21.06.1984]] года рождения, в том, что по состоянию на 03.10.2025 сведений о судимости не имеется.",
              ["Справка действительна шесть месяцев со дня выдачи."], "Начальник отдела")
    ring = "УПРАВЛЕНИЕ ВНУТРЕННИХ ДЕЛ * ЗАРЕЧЕНСКАЯ ОБЛАСТЬ * "
    return Doc("clearance", "ru", "no criminal record in two languages", [Page([*be, Gap(26), *ru],
        [sign(404, 0), seal(ring, "ДЛЯ\nСПРАВОК", 43, 0, -20, 4, 34), sign(405, 1), seal(ring, "ДЛЯ\nСПРАВОК", 44, 1, -18, 5, 34)], margin=(18, 15, 15, 24))],
        ["шесть месяцев", "Начальник отдела", "об отсутствии судимости", "03.10.2025"])


ALL = [passport, birth, birth2, clearance]
