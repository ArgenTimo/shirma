"""Documents for control: the code is not tuned on them. Made only when named: python -m corpus.make <folder> bulletin sheet invoice form"""
from . import ink
from .docs import seal, sign
from .model import Cell, Doc, Gap, Img, P, Page, Rule, T, columns


def bulletin():
    """Two columns of running text with hyphenation, as in a journal."""
    a = "justify"
    left = [P(t, a, 9.5, indent=5, after=0.6) for t in (
        "Осенью 2024 года в пойме реки Ведричь были продол\u00adжены наблюдения за коло\u00adниями береговых ласточек. Маршрут длиной 11,4 км прошли четыре раза: 2, 9, 16 и 23 сен\u00adтября.",
        "Работы велись по методике, описанной в [[KEEP|СТБ 17.13.05-29-2014]]. Для каждой колонии определяли число жилых нор, крутизну обрыва и расстоя\u00adние до воды.",
        "В полевых работах участвовали [[PERSON|Н. П. Станкевич]] и [[PERSON|Дарья Мельничук]], а обработку данных выпол\u00adнил [[PERSON|О. Гладкий]].")]
    left += [P("Результаты", size=10.5, bold=True, after=1), P("Всего учтено 7 колоний, из них 5 занимали прежние места. Среднее число нор составило 86 ± 12, что на 9 % выше показа\u00adтеля 2023 года.", a, 9.5, indent=5, after=0.6),
             P("Наибольшая колония (214 нор) расположена ниже моста на автодороге Р82, наименьшая состояла из 17 нор.", a, 9.5, indent=5, after=0)]
    right = [T([[Cell("№", bold=True), Cell("Высота, м", bold=True), Cell("Нор", bold=True), Cell("Жилых, %", bold=True)], ["1", "3,2", "86", "71"], ["2", "4,0", "214", "78"], ["3", "2,1", "17", "41"], ["4", "3,6", "95", "69"]],
               [12, 24, 18, 26], size=8.5, aligns=["center"] * 4, after=1), P("Таблица 2. Характеристики колоний", "center", 8, after=3),
             P("Обсуждение", size=10.5, bold=True, after=1),
             P("Рост числен\u00adности совпал с низким весенним паводком: уровень воды в апреле был на 43 см ниже среднего. Обрывы не размывались, и норы прошлых лет сохра\u00adнились.", a, 9.5, indent=5, after=0.6),
             P("Угрозу представляют добыча песка и рыбаки, которые спускаются к воде через колонии. Предлагаем установить два аншлага и перенести стоянку на 150 м.", a, 9.5, indent=5, after=2), Rule(1),
             P("1. Отчёт хранится в [[ORG|учреждении «Ведричский заказник»]].\n2. Среднее ± стандартная ошибка.", size=7.5, after=0)]
    return Doc("bulletin", "ru", "journal page in two columns", [Page([P("Природа и край. 2024. № 6", size=8, after=0.5), Rule(5), P("БЕРЕГОВЫЕ ЛАСТОЧКИ РЕКИ ВЕДРИЧЬ", "center", 15, True, after=1),
               P("[[PERSON|Н. П. Станкевич]], [[PERSON|О. Гладкий]]", "center", 10, after=5), columns(left, right, [87, 84], after=20), P("47", "right", 9, after=0)], margin=(14, 18, 12, 18))],
               ["Обсуждение", "214 нор", "аншлага", "86 ± 12", "Р82"])


def sheet():
    """A wide coloured table with turned headings on a landscape page."""
    grey, blue = "#d9e2ec", "#24527a"
    head = [Cell(P("Прізвище та ініціали", "center", 9, True, after=0, colour="#ffffff"), rs=2, fill=blue), Cell(P("Посада", "center", 9, True, after=0, colour="#ffffff"), rs=2, fill=blue),
            Cell(P("Відпрацьовано годин за тижнями", "center", 9, True, after=0, colour="#ffffff"), cs=5, fill=blue), Cell("Лікарняні", rs=2, turned=True), Cell("Відпустка", rs=2, turned=True), Cell("Усього", rs=2, turned=True, bold=True)]
    people = [("[[PERSON|Дзюба Р. О.]]", "слюсар-ремонтник", "40", "40", "32", "40", "16", "8", "-", "168"), ("[[PERSON|Мазур І. В.]]", "електромонтер", "40", "38", "40", "40", "16", "-", "-", "174"),
              ("[[PERSON|Олійник С. С.]]", "комірниця", "-", "-", "40", "40", "16", "-", "80", "96"), ("[[PERSON|Швець Ю. Д.]]", "водій навантажувача", "40", "40", "40", "24", "16", "16", "-", "160")]
    rows = [head, [Cell(x, align="center", fill=grey) for x in ("1", "2", "3", "4", "5")]] + [list(p) for p in people]
    rows.append([Cell("Разом", cs=2, bold=True, fill=grey)] + [Cell(x, bold=True, align="center", fill=grey) for x in ("120", "118", "152", "144", "64", "24", "80", "598")])
    return Doc("sheet", "uk", "coloured time sheet", [Page([
        P("[[ORG|ТОВ «Кременець-Агромаш»]]", size=11, bold=True, after=1), P("Табель обліку робочого часу за жовтень 2025 року", "center", 14, True, after=1), P("Дільниця № 3, цех складання", "center", 11, after=4),
        T(rows, [48, 46, 18, 18, 18, 18, 18, 14, 14, 18], size=10, aligns=["left", "left"] + ["center"] * 8, after=5), P("Умовні позначення: «-» означає відсутність на роботі.", size=9, after=6),
        P("Начальник дільниці {{36|}} [[PERSON|В. Л. Ковтун]]          Табельниця {{36|}} [[PERSON|Г. Б. Савчин]]", size=11, after=0)], [sign(201, 0), sign(202, 1)], 297, 210, (15, 20, 12, 20), "Liberation Sans")],
        ["слюсар-ремонтник", "Дільниця № 3", "жовтень 2025 року", "Начальник дільниці"])


def invoice():
    light = "#eef3e6"
    lines = [("Ceramic tile, 30 x 30 cm, matt", "46", "m²", "18.40", "846.40"), ("Tile adhesive, 25 kg", "12", "bag", "9.75", "117.00"), ("Grout, light grey, 5 kg", "6", "bag", "7.20", "43.20"), ("Delivery, zone B", "1", "", "55.00", "55.00")]
    return Doc("invoice", "en", "invoice", [Page([
        columns([P("[[ORG|Tilden & Roe Ceramics Ltd]]", size=15, bold=True, colour="#3d6b21", after=1), P("[[ADDRESS|Unit 6, Fernbank Trading Estate, Stockport SK4 1QZ]]", size=9, after=0.5), P("[[PHONE|0161 496 0337]]  |  [[EMAIL|accounts@tildenroe.example]]", size=9, after=0)],
                [P("INVOICE", "right", 20, True, after=1, colour="#3d6b21"), P("No. [[DOCNUM|TR-20588]]", "right", 10, after=0.5), P("Date: 11 June 2025\nDue: 11 July 2025", "right", 10, after=0)], [110, 64], after=8),
        columns([P("BILL TO", size=8, bold=True, spaced=1, after=1), P("[[PERSON|Mrs Imogen Hartley]]\n[[ADDRESS|29 Larch Avenue\nMacclesfield SK11 7PB]]", size=10.5, after=0)],
                [P("SHIP TO", size=8, bold=True, spaced=1, after=1), P("Same as billing address", size=10.5, after=0)], [87, 87], after=6),
        T([[Cell(x, bold=True, fill="#c9dbb5") for x in ("Description", "Qty", "Unit", "Unit price", "Amount")]] + [[Cell(x, fill=light if i % 2 else "") for x in l] for i, l in enumerate(lines)]
          + [[Cell("Subtotal", cs=4, align="right"), "1,061.60"], [Cell("VAT 20%", cs=4, align="right"), "212.32"], [Cell("Total due, GBP", cs=4, align="right", bold=True), Cell("[[AMOUNT|1,273.92]]", bold=True)]],
          [78, 18, 20, 28, 30], border="rows", size=10, aligns=["left", "right", "center", "right", "right"], after=8),
        P("Payment details", size=11, bold=True, after=1), P("Bank transfer to [[ORG|Tilden & Roe Ceramics Ltd]], sort code [[ACCOUNT|30-91-55]], account [[ACCOUNT|40718826]]. Please quote the invoice number.", size=10, after=4),
        P("//Goods remain our property until paid for in full. Claims for breakages must be made within 48 hours of delivery.//", size=9, after=14), P("VAT Reg. No. GB [[TAXID|417 2290 63]]   Registered in England No. [[TAXID|06620431]]", "center", 8, after=0)],
        [Img("logo", ink.logo(7), 178, 262, 16, 16)], margin=(18, 18, 12, 18), font="Carlito")], ["Ceramic tile", "Delivery", "48 hours", "11 June 2025", "VAT 20%", "Subtotal"])


def form():
    """An application with boxes to tick, dotted lines and small print between the lines."""
    dots = "." * 46
    return Doc("form", "ru", "application form", [Page([
        T([["", P("Начальнику [[ORG|ЖЭУ № 17]]\n[[PERSON|Лещинскому К. А.]]\nот {{70|~~[[PERSON|Яцкевич Л. Ф.]]~~}}\nпроживающего по адресу {{42|~~[[ADDRESS|ул. Полевая, 8-23]]~~}}\nтел. {{50|~~[[PHONE|+375 25 718-06-39]]~~}}", size=11, after=0)]], [76, 98], border=False, layout=True, after=10),
        P("ЗАЯВЛЕНИЕ", "center", 14, True, after=4), P("Прошу провести (нужное отметить):", size=12, after=1.5), P("☑ замену счётчика холодной воды", size=12, left=8, after=0.8), P("☐ замену счётчика горячей воды", size=12, left=8, after=0.8),
        P("☑ опломбирование после ремонта", size=12, left=8, after=0.8), P("☐ другое: " + dots, size=12, left=8, after=4),
        P("Номер счётчика {{44|~~[[DOCNUM|06184227]]~~}}, показания на день подачи {{28|~~00318~~}} куб. м.", size=12, after=4), P("Удобное время: ~~вторник, после 17:30~~ " + "." * 30, size=12, after=4),
        P("К заявлению прилагаю:\n1) копию паспорта счётчика на 2 листах;\n2) акт предыдущей поверки от 19.04.2021.", size=12, after=8),
        P("С правилами, утверждёнными [[KEEP|постановлением Совета Министров Республики Беларусь от 30.07.2014 № 788]], ознакомлен(а).", "justify", 12, after=8),
        P("{{34|~~5 мая 2025 г.~~}}                    {{40|}}", size=12, after=0), P("            (дата)                                                              (подпись)", size=8, after=10),
        T([[Cell("Заполняется работником ЖЭУ", cs=3, bold=True, align="center")], ["Заявление принято", "~~05.05.2025~~", "вх. № ~~[[DOCNUM|1142]]~~"], ["Назначено на", "", ""], ["Исполнитель", "", ""]], [70, 52, 52], size=11, after=0)],
        [sign(211, 0), Img("stamp", ink.square(["ПРИНЯТО", "05.05.2025"], colour=(150, 30, 40)), 0, 0, 40, 11, at=("cell", 1)), seal("ЖИЛИЩНО-ЭКСПЛУАТАЦИОННОЕ УПРАВЛЕНИЕ * МИНСК * ", "ЖЭУ\n№ 17", 23, 0, 46, 8, 34)])],
        ["холодной воды", "19.04.2021", "вторник", "Исполнитель", "ЗАЯВЛЕНИЕ"])


ALL = [bulletin, sheet, invoice, form]
