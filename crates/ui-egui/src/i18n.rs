//! Interface text. Every string the interface shows goes through [`t`] (the `tl!` macro), keyed by
//! its English text, so language catalogs can be added without touching the widgets. English is
//! the stable key language; the desktop shell chooses Russian by default, while tests leave the
//! language in English unless they explicitly exercise the selector.
//! As MailCraft and WordCraft.

use std::cell::Cell;

use projectcraft_engine::interchange::{Format, ImportReport, Outcome, ReportLine};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    English,
    Latvian,
    Russian,
    /// Accented look-alikes of the English text, for finding strings that skip translation.
    Pseudo,
}

// egui renders on one thread. Keeping this per-thread also keeps independent kittests from
// changing the language observed by another test while they run in parallel.
thread_local! {
    static CURRENT: Cell<Lang> = const { Cell::new(Lang::English) };
}

pub fn set_current(lang: Lang) {
    CURRENT.with(|current| current.set(lang));
}

pub fn current() -> Lang {
    CURRENT.with(Cell::get)
}

/// `s` in the interface language.
pub fn t(s: &str) -> &str {
    match current() {
        Lang::English => s,
        Lang::Latvian => latvian(s),
        Lang::Russian => russian(s),
        Lang::Pseudo => pseudo(s),
    }
}

/// A report line in the selected interface language. Task and resource names remain in the file's
/// own spelling; only the report's labels, explanations and structural words are translated.
pub fn import_report_line(line: &ReportLine) -> (String, String, String, String) {
    let lang = current();
    if lang == Lang::English || lang == Lang::Pseudo {
        return (line.outcome.label().to_owned(), line.feature.clone(), line.place.clone(), line.why.clone());
    }
    (import_outcome(line.outcome, lang).to_owned(), import_feature(&line.feature, lang), import_place(&line.place, lang), import_why(&line.why, lang))
}

/// The clipboard form of the visible import report. English deliberately delegates to the engine
/// so the CLI and the English clipboard remain byte-for-byte compatible with their tests.
pub fn import_report_text(report: &ImportReport) -> String {
    let lang = current();
    if lang == Lang::English || lang == Lang::Pseudo {
        return report.text();
    }
    let format = match (report.format, lang) {
        (Format::Mspdi, Lang::Latvian) => "XML",
        (Format::Csv, Lang::Latvian) => "CSV",
        (Format::Mspdi, Lang::Russian) => "XML",
        (Format::Csv, Lang::Russian) => "CSV",
        (_, Lang::English | Lang::Pseudo) => report.format.name(),
    };
    let (everything, parts) = match lang {
        Lang::Latvian => (
            "Viss failā tika importēts.",
            "Faila daļas pārveidotas, atmestas, saglabātas eksportam vai vēl nav importētas, un uzdevumu datumi atšķiras no faila:",
        ),
        Lang::Russian => (
            "Всё из файла импортировано.",
            "Части файла преобразованы, пропущены, сохранены для экспорта или пока не импортированы; даты некоторых задач отличаются от файла:",
        ),
        Lang::English | Lang::Pseudo => (
            "Everything in the file was imported.",
            "Parts of the file converted, dropped, kept for export or not imported yet, and tasks whose dates differ from the file's:",
        ),
    };
    let from = match lang {
        Lang::Latvian => "no",
        Lang::Russian => "из",
        Lang::English | Lang::Pseudo => "from",
    };
    let count = translate_count_unit(report.tasks, "task", false, lang);
    let imported = match (lang, report.tasks) {
        (Lang::Latvian, 1) => "Importēts",
        (Lang::Latvian, _) => "Importēti",
        (Lang::Russian, 1) => "Импортирована",
        (Lang::Russian, _) => "Импортировано",
        (Lang::English | Lang::Pseudo, _) => "Imported",
    };
    let tasks = report.tasks;
    let mut out = format!("{imported} {tasks} {count} {from} {format}.\n");
    if report.lines.is_empty() {
        out.push_str(everything);
        out.push('\n');
        return out;
    }
    out.push_str(parts);
    out.push('\n');
    for line in &report.lines {
        let (result, feature, place, why) = import_report_line(line);
        out.push_str(&format!("{result}: {feature} ({place}): {why}\n"));
    }
    out
}

fn import_outcome(outcome: Outcome, lang: Lang) -> &'static str {
    match (outcome, lang) {
        (Outcome::Converted, Lang::Latvian) => "Pārveidots",
        (Outcome::Dropped, Lang::Latvian) => "Atmests",
        (Outcome::KeptForExport, Lang::Latvian) => "Saglabāts eksportam",
        (Outcome::NotYetImported, Lang::Latvian) => "Vēl nav importēts",
        (Outcome::DatesDiffer, Lang::Latvian) => "Datumi atšķiras",
        (Outcome::Converted, Lang::Russian) => "Преобразовано",
        (Outcome::Dropped, Lang::Russian) => "Пропущено",
        (Outcome::KeptForExport, Lang::Russian) => "Сохранено для экспорта",
        (Outcome::NotYetImported, Lang::Russian) => "Пока не импортировано",
        (Outcome::DatesDiffer, Lang::Russian) => "Даты отличаются",
        (_, Lang::English | Lang::Pseudo) => "",
    }
}

fn import_feature(feature: &str, lang: Lang) -> String {
    let exact = match feature {
        "Quotes" => ("Pēdiņas", "Кавычки"),
        "Blank rows" => ("Tukšas rindas", "Пустые строки"),
        "Untitled column" => ("Kolonna bez virsraksta", "Столбец без заголовка"),
        "Untitled columns" => ("Kolonnas bez virsraksta", "Столбцы без заголовка"),
        "More columns" => ("Pārējās kolonnas", "Остальные столбцы"),
        "Project start" => ("Projekta sākums", "Начало проекта"),
        "Baseline 0" => ("Bāzes plāns 0", "Базовый план 0"),
        "Currency" => ("Valūta", "Валюта"),
        "Project calendar" => ("Projekta kalendārs", "Календарь проекта"),
        "Work weeks" => ("Darba nedēļas", "Рабочие недели"),
        "Working times" => ("Darba laiki", "Рабочее время"),
        "Calendar exceptions" => ("Kalendāra izņēmumi", "Исключения календаря"),
        "Task calendar" => ("Uzdevuma kalendārs", "Календарь задачи"),
        "Base calendar" => ("Bāzes kalendārs", "Базовый календарь"),
        "Resource calendars" => ("Resursu kalendāri", "Календари ресурсов"),
        "Custom field definitions" => ("Pielāgoto lauku definīcijas", "Определения настраиваемых полей"),
        "Outline code definitions" => ("Struktūras kodu definīcijas", "Определения кодов структуры"),
        "Scheduled from the finish date" => ("Plānošana no beigu datuma", "Планирование от даты окончания"),
        "Hours per day and week, days per month" => ("Stundas dienā un nedēļā, dienas mēnesī", "Часы в дне и неделе, дни в месяце"),
        "Project summary task" => ("Projekta kopsavilkuma uzdevums", "Сводная задача проекта"),
        "Default task type" => ("Jauno uzdevumu noklusējuma tips", "Тип новых задач по умолчанию"),
        "Blank resource rows" => ("Tukšas resursu rindas", "Пустые строки ресурсов"),
        "Resource Unique IDs" => ("Resursu unikālie ID", "Уникальные идентификаторы ресурсов"),
        "Unique IDs" => ("Unikālie ID", "Уникальные идентификatori"),
        "Duration" => ("Ilgums", "Длительность"),
        "Elapsed duration" => ("Kalendārais ilgums", "Календарная длительность"),
        "Estimated duration (?)" => ("Aptuvenais ilgums (?)", "Оценочная длительность (?)"),
        "Outline level" | "Outline Level" => ("Struktūras līmenis", "Уровень структуры"),
        "Manually scheduled" => ("Plānošana pēc faila datumiem", "Планирование по датам файла"),
        "Recurring task" => ("Atkārtots uzdevums", "Повторяющаяся задача"),
        "Progress (actuals, work and physical % complete)" => {
            ("Progress (faktiskais darbs un izpilde)", "Ход работы (фактические данные и готовность)")
        }
        "Percent complete" => ("Izpildes procents", "Процент готовности"),
        "Baselines" => ("Bāzes plāni", "Базовые планы"),
        "Notes" => ("Piezīmes", "Примечания"),
        "Hyperlink" => ("Hipersaite", "Гиперссылка"),
        "Custom fields" => ("Pielāgotie lauki", "Настраиваемые поля"),
        "Outline codes" => ("Struktūras kodi", "Коды структуры"),
        "Priority" => ("Prioritāte", "Приоритет"),
        "Leveling delay" => ("Izlīdzināšanas aizkave", "Задержка выравнивания"),
        "Timephased data" => ("Laika dati", "Данные по времени"),
        "Inserted project" => ("Ievietots projekts", "Вставленный проект"),
        "Constraint" => ("Ierobežojums", "Ограничение"),
        "Constraint date" => ("Ierobežojuma datums", "Дата ограничения"),
        "Constraint time of day" => ("Ierobežojuma laiks", "Время ограничения"),
        "Deadline" => ("Termiņš", "Крайний срок"),
        "Task type" => ("Uzdevuma tips", "Тип задачи"),
        "Effort-driven" => ("Atkarīgs no darba apjoma", "Зависимость от объёма работы"),
        "Split (Stop, Resume)" => ("Pārtraukums (apturēšana, atsākšana)", "Перерыв (остановка и возобновление)"),
        "Fixed cost" => ("Fiksētās izmaksas", "Фиксированные затраты"),
        "Amounts finer than the currency" => ("Summas ar pārāk precīzām daļām", "Суммы с лишними знаками после запятой"),
        "Fixed cost accrual" => ("Fiksēto izmaksu uzkrāšana", "Начисление фиксированных затрат"),
        "Links (predecessors)" => ("Saites (priekšgājēji)", "Связи (предшественники)"),
        "Link type" => ("Saites tips", "Тип связи"),
        "Lag" => ("Nobīde", "Запаздывание"),
        "Elapsed lag" => ("Kalendārā nobīde", "Календарное запаздывание"),
        "Percent lag" => ("Procentuālā nobīde", "Процентное запаздывание"),
        "Start and finish" => ("Sākums un beigas", "Начало и окончание"),
        "Interrupted tasks" => ("Pārtraukti uzdevumi", "Прерванные задачи"),
        "Resource names" => ("Resursu nosaukumi", "Названия ресурсов"),
        "Resource type" => ("Resursa tips", "Тип ресурса"),
        "Max Units" => ("Maksimālās vienības", "Максимальные единицы"),
        "Rates and costs" => ("Likmes un izmaksas", "Ставки и затраты"),
        "Accrue At" => ("Izmaksu uzkrāšanas brīdis", "Момент начисления"),
        "Budget resources" => ("Budžeta resursi", "Бюджетные ресурсы"),
        "Resource calendar base" => ("Resursa kalendāra bāze", "Основа календаря ресурса"),
        "Resource calendar" => ("Resursa kalendārs", "Календарь ресурса"),
        "Resource working week" => ("Resursa darba nedēļa", "Рабочая неделя ресурса"),
        "Resource calendar exceptions" => ("Resursa kalendāra izņēmumi", "Исключения календаря ресурса"),
        "Cost rate table B" | "Cost rate table C" | "Cost rate table D" | "Cost rate table E" => ("Izmaksu likmju tabula", "Таблица ставок затрат"),
        "Rates over time" => ("Likmes laika gaitā", "Изменение ставок со временем"),
        "Resource availability" => ("Resursa pieejamība", "Доступность ресурса"),
        "Resource details" => ("Resursa dati", "Данные ресурса"),
        "Assignment units" => ("Piešķīruma vienības", "Единицы назначения"),
        "Assignment work" => ("Piešķīruma darbs", "Работа по назначению"),
        "Assignment cost" => ("Piešķīruma izmaksas", "Затраты по назначению"),
        "Cost rate table on assignments" => ("Piešķīrumu izmaksu likmju tabula", "Таблица ставок затрат в назначениях"),
        "Variable material consumption" => ("Mainīgs materiāla patēriņš", "Переменный расход материала"),
        "Overtime work" => ("Virsstundu darbs", "Сверхурочная работа"),
        "Assignment delay" => ("Piešķīruma aizkave", "Задержка назначения"),
        "Assignment progress" => ("Piešķīruma progress", "Готовность назначения"),
        "Assignment timephased data" => ("Piešķīruma laika dati", "Данные назначения по времени"),
        "Resources" => ("Resursi", "Ресурсы"),
        "Assignments" => ("Piešķīrumi", "Назначения"),
        "Duration from assignments" => ("No piešķīrumiem noteiktais ilgums", "Длительность по назначениям"),
        "Task Name" => ("Uzdevuma nosaukums", "Название задачи"),
        "Predecessors" => ("Priekšgājēji", "Предшественники"),
        "Resource Names" => ("Resursu nosaukumi", "Названия ресурсов"),
        "Constraint Type" => ("Ierobežojuma tips", "Тип ограничения"),
        "Constraint Date" => ("Ierobežojuma datums", "Дата ограничения"),
        "Fixed Cost" => ("Fiksētās izmaksas", "Фиксированные затраты"),
        "Type" => ("Tips", "Тип"),
        "Effort Driven" => ("Atkarība no darba apjoma", "Зависимость от объёма работы"),
        "Leveling Delay" => ("Izlīdzināšanas aizkave", "Задержка выравнивания"),
        "Summary task fields" => ("Kopsavilkuma uzdevuma lauki", "Поля сводной задачи"),
        "Cells past the last column" => ("Šūnas aiz pēdējās kolonnas", "Ячейки после последнего столбца"),
        _ => return import_dynamic_feature(feature, lang),
    };
    match lang {
        Lang::Latvian => exact.0.to_owned(),
        Lang::Russian => exact.1.to_owned(),
        Lang::English | Lang::Pseudo => feature.to_owned(),
    }
}

fn import_dynamic_feature(feature: &str, lang: Lang) -> String {
    if let Some(contour) = feature.strip_prefix("Work contour: ") {
        let name = match (contour, lang) {
            ("Flat", Lang::Latvian) => "Vienmērīgs",
            ("Back Loaded", Lang::Latvian) => "Ar slodzi beigās",
            ("Front Loaded", Lang::Latvian) => "Ar slodzi sākumā",
            ("Double Peak", Lang::Latvian) => "Ar diviem pīķiem",
            ("Early Peak", Lang::Latvian) => "Ar agru pīķi",
            ("Late Peak", Lang::Latvian) => "Ar vēlu pīķi",
            ("Bell", Lang::Latvian) => "Zvans",
            ("Turtle", Lang::Latvian) => "Bruņurupucis",
            ("Contoured", Lang::Latvian) => "Profilēts",
            ("Flat", Lang::Russian) => "Ровный",
            ("Back Loaded", Lang::Russian) => "Нагрузка в конце",
            ("Front Loaded", Lang::Russian) => "Нагрузка в начале",
            ("Double Peak", Lang::Russian) => "Два пика",
            ("Early Peak", Lang::Russian) => "Ранний пик",
            ("Late Peak", Lang::Russian) => "Поздний пик",
            ("Bell", Lang::Russian) => "Колокол",
            ("Turtle", Lang::Russian) => "Черепаха",
            ("Contoured", Lang::Russian) => "Профильный",
            _ => return feature.to_owned(),
        };
        return match lang {
            Lang::Latvian => format!("Darba profils: {name}"),
            Lang::Russian => format!("Профиль работы: {name}"),
            Lang::English | Lang::Pseudo => feature.to_owned(),
        };
    }
    for suffix in [" column", " columns"] {
        if let Some(heading) = feature.strip_suffix(suffix) {
            let heading = match (heading, lang) {
                ("Task Name", Lang::Latvian) => "Uzdevuma nosaukums",
                ("Task Name", Lang::Russian) => "Название задачи",
                ("Duration", Lang::Latvian) => "Ilgums",
                ("Duration", Lang::Russian) => "Длительность",
                ("Predecessors", Lang::Latvian) => "Priekšgājēji",
                ("Predecessors", Lang::Russian) => "Предшественники",
                ("Resource Names", Lang::Latvian) => "Resursu nosaukumi",
                ("Resource Names", Lang::Russian) => "Названия ресурсов",
                ("Outline Level", Lang::Latvian) => "Struktūras līmenis",
                ("Outline Level", Lang::Russian) => "Уровень структуры",
                ("Constraint Type", Lang::Latvian) => "Ierobežojuma tips",
                ("Constraint Type", Lang::Russian) => "Тип ограничения",
                ("Constraint Date", Lang::Latvian) => "Ierobežojuma datums",
                ("Constraint Date", Lang::Russian) => "Дата ограничения",
                ("Deadline", Lang::Latvian) => "Termiņš",
                ("Deadline", Lang::Russian) => "Крайний срок",
                ("Notes", Lang::Latvian) => "Piezīmes",
                ("Notes", Lang::Russian) => "Примечания",
                ("Finish", Lang::Latvian) => "Beigas",
                ("Finish", Lang::Russian) => "Окончание",
                ("Work", Lang::Latvian) => "Darbs",
                ("Work", Lang::Russian) => "Работа",
                ("Cost", Lang::Latvian) => "Izmaksas",
                ("Cost", Lang::Russian) => "Затраты",
                ("Unique ID", Lang::Latvian) => "Unikālais ID",
                ("Unique ID", Lang::Russian) => "Уникальный идентификатор",
                _ => heading,
            };
            return match (suffix, lang) {
                (" column", Lang::Latvian) => format!("{heading} kolonna"),
                (" columns", Lang::Latvian) => format!("{heading} kolonnas"),
                (" column", Lang::Russian) => format!("{heading} — столбец"),
                (" columns", Lang::Russian) => format!("{heading} — столбцы"),
                _ => feature.to_owned(),
            };
        }
    }
    feature.to_owned()
}

/// Translate only the report's structural text in a location. The task/resource names following
/// `ID`, `Row` and `UID` are intentionally not passed through the word dictionary.
fn import_place(place: &str, lang: Lang) -> String {
    let (id, uid, row, project, tasks, resources, column, columns, to) = match lang {
        Lang::Latvian => ("Ieraksts ", "Ieraksts ", "Rinda ", "Projekts", "Uzdevumi", "Resursi", "Kolonna ", "Kolonnas ", " līdz "),
        Lang::Russian => ("Запись ", "Запись ", "Строка ", "Проект", "Задачи", "Ресурсы", "Столбец ", "Столбцы ", " → "),
        Lang::English | Lang::Pseudo => return place.to_owned(),
    };
    let mut out = place.to_owned();
    if out == "Project" {
        return project.to_owned();
    }
    if out == "Tasks" {
        return tasks.to_owned();
    }
    if out == "Resources" {
        return resources.to_owned();
    }
    if out == "All resources" {
        return match lang {
            Lang::Latvian => "Visi resursi".to_owned(),
            Lang::Russian => "Все ресурсы".to_owned(),
            Lang::English | Lang::Pseudo => out,
        };
    }
    if let Some(limit) = out.strip_prefix("Columns past the ") {
        return match lang {
            Lang::Latvian => format!("Kolonnas pēc {limit}"),
            Lang::Russian => format!("Столбцы после {limit}"),
            Lang::English | Lang::Pseudo => out,
        };
    }
    out = out.replace(" to ID ", &format!("{to}{id}"));
    out = replace_id_markers(&out, id);
    if out.starts_with("UID ") {
        out = out.replacen("UID ", uid, 1);
    }
    out = out.replace(" (UID ", &format!(" ({uid}"));
    out = out.replace(
        ", not in the file",
        match lang {
            Lang::Latvian => ", failā nav",
            Lang::Russian => ", nav failā",
            Lang::English | Lang::Pseudo => ", not in the file",
        },
    );
    out = out.replace(
        &format!(" on {id}"),
        match lang {
            Lang::Latvian => " — Ieraksts ",
            Lang::Russian => " — Запись ",
            Lang::English | Lang::Pseudo => " on ID ",
        },
    );
    if let Some(rest) = out.strip_prefix("Row ") {
        out = format!("{row}{rest}");
    }
    if let Some(rest) = out.strip_prefix("Column ") {
        out = format!("{column}{rest}");
    } else if let Some(rest) = out.strip_prefix("Columns ") {
        out = format!("{columns}{rest}");
    }
    translate_place_counts(&out, lang)
}

fn translate_place_counts(place: &str, lang: Lang) -> String {
    let mut out = place.to_owned();
    if let Some((left, right)) = out.rsplit_once(" and ")
        && let Some((count, unit)) = right.split_once(" more ")
        && count.chars().all(|c| c.is_ascii_digit())
    {
        let n = count.parse::<usize>().unwrap_or(0);
        let unit = translate_count_unit(n, unit, true, lang);
        out = format!("{left}{}{}", if lang == Lang::Latvian { " un " } else { " и " }, unit);
    }
    if let Some((count, unit)) = out.split_once(' ')
        && count.chars().all(|c| c.is_ascii_digit())
    {
        let n = count.parse::<usize>().unwrap_or(0);
        let translated = translate_count_unit(n, unit, false, lang);
        if translated != unit {
            out = format!("{count} {translated}");
        }
    }
    out
}

fn translate_count_unit(n: usize, unit: &str, more: bool, lang: Lang) -> String {
    let singular = unit.trim_end_matches('s');
    let word = match (singular, lang) {
        ("row", Lang::Latvian) => {
            if n == 1 {
                "rinda"
            } else {
                "rindas"
            }
        }
        ("task", Lang::Latvian) => {
            if n == 1 {
                "uzdevums"
            } else {
                "uzdevumi"
            }
        }
        ("resource", Lang::Latvian) => {
            if n == 1 {
                "resurss"
            } else {
                "resursi"
            }
        }
        ("assignment", Lang::Latvian) => {
            if n == 1 {
                "piešķīrums"
            } else {
                "piešķīrumi"
            }
        }
        ("link", Lang::Latvian) => {
            if n == 1 {
                "saite"
            } else {
                "saites"
            }
        }
        ("calendar", Lang::Latvian) => {
            if n == 1 {
                "kalendārs"
            } else {
                "kalendāri"
            }
        }
        ("exception", Lang::Latvian) => {
            if n == 1 {
                "izņēmums"
            } else {
                "izņēmumi"
            }
        }
        ("field", Lang::Latvian) => {
            if n == 1 {
                "lauks"
            } else {
                "lauki"
            }
        }
        ("work week", Lang::Latvian) => {
            if n == 1 {
                "darba nedēļa"
            } else {
                "darba nedēļas"
            }
        }
        ("row", Lang::Russian) => russian_plural(n, "строка", "строки", "строк"),
        ("task", Lang::Russian) => russian_plural(n, "задача", "задачи", "задач"),
        ("resource", Lang::Russian) => russian_plural(n, "ресурс", "ресурса", "ресурсов"),
        ("assignment", Lang::Russian) => russian_plural(n, "назначение", "назначения", "назначений"),
        ("link", Lang::Russian) => russian_plural(n, "связь", "связи", "связей"),
        ("calendar", Lang::Russian) => russian_plural(n, "календарь", "календаря", "календарей"),
        ("exception", Lang::Russian) => russian_plural(n, "исключение", "исключения", "исключений"),
        ("field", Lang::Russian) => russian_plural(n, "поле", "поля", "полей"),
        ("work week", Lang::Russian) => russian_plural(n, "рабочая неделя", "рабочие недели", "рабочих недель"),
        _ => return unit.to_owned(),
    };
    if more {
        match lang {
            Lang::Latvian => format!("vēl {n} {word}"),
            Lang::Russian => format!("ещё {n} {word}"),
            Lang::English | Lang::Pseudo => format!("{n} {unit}"),
        }
    } else {
        word.to_owned()
    }
}

fn russian_plural(n: usize, one: &'static str, few: &'static str, many: &'static str) -> &'static str {
    let last = n % 10;
    let last_two = n % 100;
    if last == 1 && last_two != 11 {
        one
    } else if (2..=4).contains(&last) && !(12..=14).contains(&last_two) {
        few
    } else {
        many
    }
}

/// Replace the report's `ID` marker, but not an `ID ` sequence that happens to be part of a task
/// or resource name.
fn replace_id_markers(text: &str, marker: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text.get(i..i + 3) == Some("ID ") {
            let prefix = &text[..i];
            if i == 0 || prefix.ends_with(", ") || prefix.ends_with(": ") {
                out.push_str(marker);
                i += 3;
                continue;
            }
        }
        let Some(ch) = text[i..].chars().next() else { break };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn import_why(why: &str, lang: Lang) -> String {
    if matches!(lang, Lang::English | Lang::Pseudo) {
        return why.to_owned();
    }
    if let Some(translated) = fixed_import_why(why, lang) {
        return translated.to_owned();
    }
    if let Some(translated) = more_fixed_import_why(why, lang) {
        return translated.to_owned();
    }
    if let Some(rest) = why.strip_prefix("the file defines more than ")
        && let Some(limit) = rest.strip_suffix("; the rest are not read")
    {
        return match lang {
            Lang::Latvian => format!("Failā definēts vairāk nekā {limit}; pārējie lauki nav nolasīti"),
            Lang::Russian => format!("В файле определено больше {limit}; остальные поля не прочитаны"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("the project allows at most ")
        && let Some(limit) = rest.strip_suffix(" custom columns or the name is already used")
    {
        return match lang {
            Lang::Latvian => format!("Projektā var būt ne vairāk kā {limit} pielāgotas kolonnas vai arī nosaukums jau tiek izmantots"),
            Lang::Russian => format!("В проекте может быть не более {limit} своих колонок или такое имя уже используется"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(digits) = why.strip_suffix(" values past the per-task limit were dropped")
        && !digits.is_empty()
        && digits.chars().all(|character| character.is_ascii_digit())
    {
        return match lang {
            Lang::Latvian => format!("Atmestas {digits} vērtības, kas pārsniedz viena uzdevuma ierobežojumu"),
            Lang::Russian => format!("Удалены значения ({digits}), превышающие ограничение для одной работы"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(digits) = why.strip_suffix(" decimal places is more than a currency has; the currency's own are used") {
        return match lang {
            Lang::Latvian => format!("Failā norādītas {digits} decimālvietas, bet valūtai to ir par daudz; izmantots valūtas standarta skaits"),
            Lang::Russian => {
                format!("В файле указано знаков после запятой: {digits}, но для валюты это слишком много; взято стандартное число валюты")
            }
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("a project holds at most ")
        && let Some((limit, _)) = rest.split_once(" resources; the rest and their assignments are dropped")
    {
        return match lang {
            Lang::Latvian => format!("Projektā var būt ne vairāk kā {limit} resursu; pārējie resursi un to piešķīrumi atmesti"),
            Lang::Russian => format!("В проекте может быть не более {limit} ресурсов; остальные ресурсы и их назначения удалены"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("ProjectCraft reads the first ")
        && let Some(limit) = rest.strip_suffix(" columns")
    {
        return match lang {
            Lang::Latvian => format!("Programma nolasa pirmās {limit} kolonnas"),
            Lang::Russian => format!("Программа читает первые {limit} столбцов"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(_details) = why.strip_prefix("they couldn't be imported:") {
        return match lang {
            Lang::Latvian => "Resursus nevarēja importēt; tie nav pievienoti".to_owned(),
            Lang::Russian => "Ресурсы не удалось импортировать; они не добавлены".to_owned(),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if why.starts_with("ProjectCraft couldn't schedule the project to compare its dates:") {
        return match lang {
            Lang::Latvian => "Programma nevarēja aprēķināt projekta datumus salīdzināšanai".to_owned(),
            Lang::Russian => "Не удалось рассчитать даты проекта для сравнения".to_owned(),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("a calendar holds at most ")
        && let Some(limit) = rest.strip_suffix(" exception days; the days after that are dropped and follow the working week")
    {
        return match lang {
            Lang::Latvian => format!("Kalendārā var būt ne vairāk kā {limit} izņēmuma dienu; pārējās dienas atmestas un seko darba nedēļai"),
            Lang::Russian => format!("В календаре может быть не более {limit} дней-исключений; остальные дни удалены и следуют рабочей неделе"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("the file holds more than ")
        && let Some(limit) = rest.strip_suffix(" exceptions; the rest are dropped")
    {
        return match lang {
            Lang::Latvian => format!("Failā ir vairāk nekā {limit} izņēmumu; pārējie atmesti"),
            Lang::Russian => format!("В файле больше {limit} исключений; остальные удалены"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("the file gives no currency code; ")
        && let Some(code) = rest.strip_suffix(" is used with the file's symbol and decimal places")
    {
        return match lang {
            Lang::Latvian => format!("Failā nav valūtas koda; izmantots kods {code} ar faila simbolu un decimāldaļām"),
            Lang::Russian => format!("В файле нет кода валюты; взят код {code} с символом и знаками после запятой из файла"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("the symbol `")
        && let Some((symbol, rest)) = rest.split_once("` could be mistaken for part of an amount or is too long; ")
        && let Some(used) = rest.strip_suffix(" used")
    {
        return match lang {
            Lang::Latvian => format!("Simboli {symbol} var sajaukt ar summas daļu vai ir pārāk garš; izmantots {used}"),
            Lang::Russian => format!("Символ {symbol} можно принять за часть суммы или он слишком длинный; использован {used}"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("the file has ")
        && let Some((file_start, rest)) = rest.split_once(" to ")
        && let Some((file_finish, rest)) = rest.split_once("; ProjectCraft works out ")
        && let Some((our_start, our_finish)) = rest.split_once(" to ")
    {
        let [file_start, file_finish, our_start, our_finish] = [file_start, file_finish, our_start, our_finish].map(local_dates);
        return match lang {
            Lang::Latvian => format!("Failā norādīts no {file_start} līdz {file_finish}; ProjectCraft aprēķina no {our_start} līdz {our_finish}"),
            Lang::Russian => format!("В файле указано: с {file_start} по {file_finish}; ProjectCraft рассчитывает: с {our_start} по {our_finish}"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("the file has ")
        && let Some((file_start, rest)) = rest.split_once(" to ")
        && let Some((file_finish, tail)) = rest.split_once("; the interruption itself is not shown")
    {
        let [file_start, file_finish] = [file_start, file_finish].map(local_dates);
        return match lang {
            Lang::Latvian => format!("Failā norādīts no {file_start} līdz {file_finish}; pats pārtraukums netiek rādīts"),
            Lang::Russian => format!("В файле указано: с {file_start} по {file_finish}; сам перерыв не показан"),
            Lang::English | Lang::Pseudo => format!("{file_start}{tail}"),
        };
    }
    if let Some((raw, shown)) = why
        .strip_suffix(": ProjectCraft counts lags in working time, so the elapsed span is the same number of working units")
        .and_then(|s| s.split_once(" read as "))
    {
        return match lang {
            Lang::Latvian => format!(
                "Nobīde {raw} nolasīta kā {shown}: nobīdes tiek rēķinātas darba laikā, tāpēc kalendārais ilgums kļūst par tikpat daudz darba vienībām"
            ),
            Lang::Russian => format!(
                "Запаздывание {raw} прочитано как {shown}: запаздывания считаются в рабочем времени, поэтому календарный промежуток превращён в такое же число рабочих единиц"
            ),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_suffix(": ProjectCraft counts lags in working time")
        && let Some((percent, rest)) = rest.split_once("% of the predecessor's ")
        && let Some((duration, lag)) = rest.split_once(" read as ")
    {
        return match lang {
            Lang::Latvian => format!("{percent}% no priekšgājēja ilguma {duration} nolasīti kā {lag}: nobīdes tiek rēķinātas darba laikā"),
            Lang::Russian => {
                format!("{percent}% длительности предшественника ({duration}) прочитаны как {lag}: запаздывания считаются в рабочем времени")
            }
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(date) = why.strip_prefix("a CSV has no project start; the earliest constraint date, ").and_then(|s| s.strip_suffix(", is used")) {
        let date = local_dates(date);
        return match lang {
            Lang::Latvian => format!("CSV failam nav projekta sākuma; izmantots agrākais ierobežojuma datums: {date}"),
            Lang::Russian => format!("В CSV нет начала проекта; взята самая ранняя дата ограничения: {date}"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("a CSV has no project start; the earliest Start in the file, ")
        && let Some(date) = rest.strip_suffix(", is used")
    {
        let date = local_dates(date);
        return match lang {
            Lang::Latvian => format!("CSV failam nav projekta sākuma; izmantots agrākais sākums failā: {date}"),
            Lang::Russian => format!("В CSV нет начала проекта; взято самое раннее начало из файла: {date}"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("a CSV has no project start; ")
        && let Some(date) = rest.strip_suffix(" is used: set it in Project Information")
    {
        return match lang {
            Lang::Latvian => format!("CSV failam nav projekta sākuma; izmantots {date}; sākumu var iestatīt projekta informācijā"),
            Lang::Russian => format!("В CSV нет начала проекта; взято {date}; начало можно задать в сведениях о проекте"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("a CSV has no currency; the amounts' symbol, ")
        && let Some((symbol, code)) = rest.split_once(", is read as ")
    {
        return match lang {
            Lang::Latvian => format!("CSV failā nav valūtas; summu simbols {symbol} nolasīts kā {code}"),
            Lang::Russian => format!("В CSV нет валюты; символ сумм {symbol} прочитан как {code}"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix('`')
        && let Some((code, _)) = rest.split_once("` isn't a currency code")
    {
        return match lang {
            Lang::Latvian => format!("{code} nav valūtas kods (vajadzīgi trīs burti, piemēram, GBP); izmantotas sterliņu mārciņas"),
            Lang::Russian => format!("{code} не является кодом валюты (нужны три буквы, например GBP); выбраны фунты стерлингов"),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    if let Some(rest) = why.strip_prefix("unreadable; the task has no resources (")
        && rest.strip_suffix(')').is_some()
    {
        return match lang {
            Lang::Latvian => "Vērtību nevar nolasīt; uzdevumam nav resursu".to_owned(),
            Lang::Russian => "Значение не читается; у задачи нет ресурсов".to_owned(),
            Lang::English | Lang::Pseudo => why.to_owned(),
        };
    }
    // Unknown text is returned as one complete sentence. It must never be made into a hybrid by
    // translating a few recognizable words around an English remainder.
    why.to_owned()
}

fn fixed_import_why(why: &str, lang: Lang) -> Option<&'static str> {
    let text = match why {
        "kept for export, not shown here" => ("Saglabāts eksportam, šeit netiek rādīts", "Сохранено для экспорта, здесь не отображается"),
        "the file gives none; 1 day used" => ("Failā nav ilguma; izmantota 1 diena", "В файле нет длительности; взят 1 день"),
        "unreadable; 1 day used" => ("Ilgumu nevar nolasīt; izmantota 1 diena", "Длительность не читается; взят 1 день"),
        "negative; read as 0 (a milestone)" => ("Negatīvs ilgums nolasīts kā 0 (atskaites punkts)", "Отрицательная длительность принята за 0 (веха)"),
        "longer than ProjectCraft holds; cut to 100,000 days" => {
            ("Ilgums pārsniedz atļauto; samazināts līdz 100 000 dienām", "Длительность слишком велика; сокращена до 100 000 дней")
        }
        "ProjectCraft counts durations in working time, so the elapsed span is the same number of working units (3ed becomes 3d, for example)" => (
            "Ilgums tiek rēķināts darba laikā, tāpēc kalendārais ilgums kļūst par tikpat daudz darba vienībām (piemēram, 3ed kļūst par 3d)",
            "Длительность считается в рабочем времени, поэтому календарный промежуток превращён в такое же число рабочих единиц (например, 3ed становится 3d)",
        ),
        "ProjectCraft has no estimate mark; the duration is kept" => {
            ("Aptuvenā ilguma atzīme netiek atbalstīta; ilgums saglabāts", "Метка оценочной длительности не поддерживается; длительность сохранена")
        }
        "deeper than the row above allows; moved up to fit the outline" => {
            ("Līmenis ir par dziļu; uzdevums pārvietots uz pieļaujamo līmeni", "Уровень глубже допустимого; задача поднята на подходящий уровень")
        }
        "the recurrence is dropped; its occurrences are imported as ordinary tasks under a summary task" => (
            "Atkārtošanās netiek importēta; tās reizes importētas kā parasti uzdevumi zem kopsavilkuma uzdevuma",
            "Повторение не импортировано; его вхождения импортированы как обычные задачи в сводной задаче",
        ),
        "duration percent complete is kept; other tracking fields are not supported yet" => (
            "Ilguma izpildes procents saglabāts; pārējie progresa dati vēl netiek atbalstīti",
            "Процент готовности по длительности сохранён; остальные данные о ходе работы пока не поддерживаются",
        ),
        "unreadable or outside 0 to 100; imported as 0" => (
            "Vērtība nav nolasāma vai nav no 0 līdz 100; importēta kā 0",
            "Значение не читается или не входит в диапазон от 0 до 100; импортировано как 0",
        ),
        "baselines come in a later version" => ("Bāzes plāni būs pieejami vēlāk", "Базовые планы появятся в следующей версии"),
        "Baseline 0 was imported as the original plan." => {
            ("Bāzes plāns 0 importēts kā sākotnējais plāns.", "Базовый план 0 импортирован как исходный план.")
        }
        "ProjectCraft doesn't hold task notes yet" => ("Uzdevumu piezīmes vēl netiek glabātas", "Примечания задач пока не поддерживаются"),
        "ProjectCraft doesn't hold hyperlinks yet" => ("Hipersaites vēl netiek glabātas", "Гиперссылки пока не поддерживаются"),
        "ProjectCraft doesn't hold custom fields yet" => ("Pielāgotie lauki vēl netiek glabāti", "Настраиваемые поля пока не поддерживаются"),
        "the definitions could not be read as custom task fields" => {
            ("Definīcijas nevarēja nolasīt kā pielāgotus uzdevumu laukus", "Определения не удалось прочитать как свои поля задач")
        }
        "more task custom fields than the project allows; the rest are not read" => (
            "Failā ir vairāk pielāgotu uzdevumu lauku, nekā projektā atļauts; pārējie nav nolasīti",
            "В файле больше своих полей задач, чем разрешено проектом; остальные не прочитаны",
        ),
        "MSPDI custom field mapping is not supported yet" => {
            ("MSPDI pielāgoto lauku kartēšana vēl netiek atbalstīta", "Сопоставление настраиваемых полей MSPDI пока не поддерживается")
        }
        "ProjectCraft doesn't hold custom outline codes yet" => {
            ("Pielāgotie struktūras kodi vēl netiek glabāti", "Настраиваемые коды структуры пока не поддерживаются")
        }
        "unreadable or outside 0 to 1,000; brought within it (500 if unreadable)" => (
            "Vērtība nav nolasāma vai nav no 0 līdz 1 000; izmantota pieļaujamā vērtība (500, ja nolasīt nevar)",
            "Значение не читается или не входит в диапазон от 0 до 1 000; взято допустимое значение (500, если прочитать нельзя)",
        ),
        "ProjectCraft works out each day's work itself" => {
            ("Katrai dienai nepieciešamo darbu aprēķina programma", "Работа на каждый день рассчитывается программой")
        }
        "inserted projects are imported as ordinary tasks" => {
            ("Ievietotie projekti importēti kā parasti uzdevumi", "Вставленные проекты импортированы как обычные задачи")
        }
        "the file gives no start date; 1970-01-01 used" => {
            ("Failā nav sākuma datuma; izmantots 1970-01-01", "В файле нет даты начала; взято 1970-01-01")
        }
        "scheduled from the start date instead; scheduling from the finish comes later" => (
            "Plānošana sākta no sākuma datuma; plānošana no beigu datuma būs vēlāk",
            "Планирование начато от даты начала; планирование от даты окончания появится позже",
        ),
        "work weeks come in a later version; the default week is used all year" => (
            "Īpašas darba nedēļas būs pieejamas vēlāk; visu gadu izmantota noklusējuma nedēļa",
            "Особые рабочие недели появятся позже; весь год используется обычная неделя",
        ),
        "only the project calendar is imported; no task uses this one" => (
            "Importēts tikai projekta kalendārs; neviens uzdevums šo kalendāru neizmanto",
            "Импортирован только календарь проекта; ни одна задача его не использует",
        ),
        "no resource uses this calendar" => ("Neviens resurss šo kalendāru neizmanto", "Ни один ресурс не использует этот календарь"),
        "ProjectCraft schedules every task on the project calendar; these tasks are scheduled on it" => (
            "Visi uzdevumi tiek plānoti pēc projekta kalendāra; arī šie uzdevumi pārcelti uz to",
            "Все задачи планируются по календарю проекта; эти задачи переведены на него",
        ),
        "unreadable, overlapping or out of order; the day follows the project calendar" => (
            "Darba laiki nav nolasāmi, pārklājas vai nav pareizā secībā; diena seko projekta kalendāram",
            "Рабочее время не читается, пересекается или задано не по порядку; день следует календарю проекта",
        ),
        "no working weekday; the Standard week is used" => {
            ("Nav nevienas darba dienas; izmantota standarta nedēļa", "Нет рабочих дней недели; использована обычная неделя")
        }
        "unreadable, overlapping or out of order; the Standard times are used" => (
            "Darba laiki nav nolasāmi, pārklājas vai nav pareizā secībā; izmantots standarta darba laiks",
            "Рабочее время не читается, пересекается или задано не по порядку; взято обычное рабочее время",
        ),
        "ProjectCraft rolls the whole project up itself" => ("Programma pati izveido projekta kopsavilkumu", "Программа сама создаёт сводку проекта"),
        "ProjectCraft has no blank rows" => ("Projektā nav tukšu rindu", "В проекте нет пустых строк"),
        "missing, repeated or out of range in the file; the tasks are numbered from 1" => (
            "Failā ID trūkst, atkārtojas vai nav pieļaujamā diapazonā; uzdevumi numurēti no 1",
            "В файле идентификаторы отсутствуют, повторяются или вне диапазона; задачи пронумерованы начиная с 1",
        ),
        "missing, repeated or out of range in the file; the resources are numbered from 1" => (
            "Failā resursu ID trūkst, atkārtojas vai nav pieļaujamā diapazonā; resursi numurēti no 1",
            "В файле идентификаторы ресурсов отсутствуют, повторяются или вне диапазона; ресурсы пронумерованы начиная с 1",
        ),
        "the file's finish is kept by extending the task; the interruption itself is not shown" => (
            "Faila beigas saglabātas, pagarinot uzdevumu; pats pārtraukums netiek rādīts",
            "Окончание из файла сохранено: задача продлена; сам перерыв не показан",
        ),
        "the constraint type code isn't one of Project's (0 to 7); As Soon As Possible used" => (
            "Ierobežojuma koda nav diapazonā no 0 līdz 7; izmantots “Pēc iespējas ātrāk”",
            "Код ограничения не входит в диапазон от 0 до 7; выбрано «Как можно скорее»",
        ),
        "the constraint needs a date and the file gives none that can be read; As Soon As Possible used" => (
            "Ierobežojumam vajag datumu, bet failā nolasāma datuma nav; izmantots “Pēc iespējas ātrāk”",
            "Для ограничения нужна дата, но в файле нет читаемой даты; выбрано «Как можно скорее»",
        ),
        "more than 100,000 days from the project start; moved to 100,000 days from it" => (
            "Datums ir tālāk nekā 100 000 dienu no projekta sākuma; pārvietots uz 100 000 dienām",
            "Дата дальше чем на 100 000 дней от начала проекта; перенесена на 100 000 дней",
        ),
        "unreadable; the task has no deadline" => {
            ("Termiņu nevar nolasīt; uzdevumam termiņa nav", "Крайний срок не читается; у задачи нет крайнего срока")
        }
        "the task type code isn't one of Project's (0 to 2); Fixed Units used" => (
            "Uzdevuma tips nav no 0 līdz 2; izmantotas fiksētas vienības",
            "Код типа задачи не входит в диапазон от 0 до 2; выбраны фиксированные единицы",
        ),
        "a Fixed Work task is always effort-driven; made effort-driven" => (
            "Uzdevums ar fiksētu darbu vienmēr ir atkarīgs no darba apjoma; šis iestatījums ieslēgts",
            "Задача с фиксированной работой всегда зависит от объёма работы; настройка включена",
        ),
        "work stops on one date and resumes on a later one; ProjectCraft schedules each task in one piece" => (
            "Darbs apstājas vienā datumā un atsākas vēlāk; uzdevums tiek plānots nepārtraukti",
            "Работа останавливается в один день и возобновляется позже; задача планируется непрерывно",
        ),
        "negative, unreadable or larger than ProjectCraft holds; 0 or the largest amount (ten billion) used" => (
            "Summa ir negatīva, nenolasāma vai pārāk liela; izmantota 0 vai maksimālā summa (10 miljardi)",
            "Сумма отрицательная, нечитаемая или слишком большая; взято 0 или максимальное значение (10 миллиардов)",
        ),
        "rounded half to even to the currency's smallest unit (the penny for pounds)" => (
            "Noapaļots līdz valūtas mazākajai vienībai pēc pāra noapaļošanas (mārciņām — līdz pensam)",
            "Округлено до минимальной единицы валюты методом округления к ближайшему чётному (для фунтов — до пенса)",
        ),
        "a link between a summary task and its own subtask; that link is dropped" => (
            "Saite savieno kopsavilkuma uzdevumu ar tā apakšuzdevumu; saite atmesta",
            "Связь соединяет сводную задачу с её подзадачей; связь удалена",
        ),
        "a predecessor that isn't a task in the file; that link is dropped" => {
            ("Priekšgājējs nav uzdevums šajā failā; saite atmesta", "Предшественник отсутствует среди задач файла; связь удалена")
        }
        "a task can't be its own predecessor; that link is dropped" => {
            ("Uzdevums nevar būt pats sev priekšgājējs; saite atmesta", "Задача не может быть собственным предшественником; связь удалена")
        }
        "the same predecessor twice; the first link is kept" => {
            ("Tas pats priekšgājējs norādīts divreiz; saglabāta pirmā saite", "Один и тот же предшественник указан дважды; сохранена первая связь")
        }
        "a predecessor in another project; ProjectCraft links tasks within a project, so that link is dropped" => (
            "Priekšgājējs ir citā projektā; saites darbojas tikai vienā projektā, tāpēc saite atmesta",
            "Предшественник находится в другом проекте; связи работают только внутри проекта, поэтому связь удалена",
        ),
        "a link that would close a loop of links; that link is dropped" => {
            ("Saite izveidotu saišu loku; saite atmesta", "Связь замкнула бы цикл; связь удалена")
        }
        "not one of FF, FS, SF and SS; finish-to-start used" => {
            ("Saites tips nav FF, FS, SF vai SS; izmantots “beigas–sākums”", "Тип связи не FF, FS, SF или SS; выбрана связь «окончание–начало»")
        }
        "unreadable; no lag used" => ("Nobīdi nevar nolasīt; nobīde netiek izmantota", "Запаздывание не читается; запаздывание не используется"),
        "converted to working time, as the lags before them" => {
            ("Pārvērstas darba laikā, tāpat kā iepriekšējās nobīdes", "Переведены в рабочее время, как и предыдущие запаздывания")
        }
        "converted to working time from their predecessors' durations, as the lags before them" => (
            "Pārvērstas darba laikā, ņemot vērā priekšgājēju ilgumu, tāpat kā iepriekšējās nobīdes",
            "Переведены в рабочее время с учётом длительности предшественников, как и предыдущие запаздывания",
        ),
        "their dates differ from the file's too" => ("Arī šo uzdevumu datumi atšķiras no faila", "Даты этих задач тоже отличаются от файла"),
        "empty; the task is imported without a name" => {
            ("Nosaukums ir tukšs; uzdevums importēts bez nosaukuma", "Название пустое; задача импортирована без названия")
        }
        "line breaks in the name are read as spaces" => {
            ("Rindkopas pārtraukumi nosaukumā nolasīti kā atstarpes", "Переносы строк в названии прочитаны как пробелы")
        }
        "unreadable or out of range (1 to 100); level 1 used" => {
            ("Līmenis nav nolasāms vai nav no 1 līdz 100; izmantots 1. līmenis", "Уровень не читается или вне диапазона от 1 до 100; взят уровень 1")
        }
        "unreadable (a column without a heading isn't read)" => ("Kolonna bez virsraksta netiek lasīta", "Столбец без заголовка не читается"),
        "a column without a heading isn't read" => ("Kolonna bez virsraksta netiek lasīta", "Столбец без заголовка не читается"),
        "a cell without a heading isn't read" => ("Šūna bez virsraksta netiek lasīta", "Ячейка без заголовка не читается"),
        "ProjectCraft doesn't read this column from CSV yet" => ("Šī CSV kolonna vēl netiek lasīta", "Этот столбец CSV пока не читается"),
        "the same column again; the first is read" => ("Kolonna atkārtojas; nolasīta pirmā", "Столбец повторяется; прочитан первый"),
        "ProjectCraft works out every task's dates; the file's are not used" => (
            "Visu uzdevumu datumus aprēķina programma; faila datumi netiek izmantoti",
            "Даты всех задач рассчитываются программой; даты из файла не используются",
        ),
        "ProjectCraft works out every task's dates; the earliest start is the project's start" => (
            "Datumus aprēķina programma; agrākais sākums kļūst par projekta sākumu",
            "Даты рассчитываются программой; самое раннее начало становится началом проекта",
        ),
        "ProjectCraft works out each task's cost from its resources and fixed cost; the file's are not used" => (
            "Izmaksas aprēķina no resursiem un fiksētajām izmaksām; faila izmaksas netiek izmantotas",
            "Затраты рассчитываются по ресурсам и фиксированным затратам; затраты из файла не используются",
        ),
        "ProjectCraft works out each task's work from its duration and Resource Names; the file's are not used" => (
            "Darbu aprēķina no ilguma un resursu nosaukumiem; faila darbs netiek izmantots",
            "Работа рассчитывается по длительности и названиям ресурсов; работа из файла не используется",
        ),
        "tasks are numbered from 1 in the file's order" => {
            ("Uzdevumi faila secībā numurēti no 1", "Задачи в порядке файла пронумерованы начиная с 1")
        }
        "empty, used twice (in any case) or holding [ ] or a comma, which separate names in the Resource Names column; made unique, with ( ) and ; instead" => {
            (
                "Nosaukums ir tukšs, atkārtojas vai satur [ ], komatu; resursu kolonnai izveidots unikāls nosaukums ar ( ) un ;",
                "Название пустое, повторяется или содержит [ ] либо запятую; для столбца ресурсов создано уникальное имя с ( ) и ;",
            )
        }
        "the type code isn't one of Project's (0 material, 1 work, 2 cost); a work resource" => (
            "Resursa tips nav 0 (materiāls), 1 (darbs) vai 2 (izmaksas); izmantots darba resurss",
            "Код типа ресурса не 0 (материал), 1 (работа) или 2 (затраты); выбран рабочий ресурс",
        ),
        "ProjectCraft has no budget resources; imported as ordinary resources" => (
            "Budžeta resursi netiek atbalstīti; importēti kā parasti resursi",
            "Бюджетные ресурсы не поддерживаются; импортированы как обычные ресурсы",
        ),
        "ProjectCraft doesn't schedule overtime yet; all the work is regular work" => {
            ("Virsstundas vēl netiek plānotas; viss darbs ir parasts darbs", "Сверхурочная работа пока не планируется; вся работа считается обычной")
        }
        "each assignment starts with its task in ProjectCraft" => {
            ("Katrs piešķīrums sākas kopā ar uzdevumu", "Каждое назначение начинается вместе с задачей")
        }
        "tracking comes in a later version" => ("Progresa uzskaite būs pieejama vēlāk", "Учёт хода работы появится позже"),
        "a task takes at most 1,000 resources" => {
            ("Vienam uzdevumam var būt ne vairāk kā 1 000 resursu", "У задачи может быть не более 1 000 ресурсов")
        }
        "a project holds at most 1,000,000 assignments" => {
            ("Projektā var būt ne vairāk kā 1 000 000 piešķīrumu", "В проекте может быть не более 1 000 000 назначений")
        }
        "to the project summary task, which ProjectCraft rolls up itself" => (
            "Piešķīrums ir projekta kopsavilkuma uzdevumam, ko programma izveido pati",
            "Назначение относится к сводной задаче проекта, которую программа создаёт сама",
        ),
        "its task isn't in the file, or was a blank row" => {
            ("Saistītais uzdevums nav failā vai bija tukša rinda", "Связанной задачи нет в файле или это была пустая строка")
        }
        "its resource isn't in the file, or was left out" => {
            ("Saistītā resursa nav failā vai tas tika atmests", "Связанного ресурса нет в файле или он был удалён")
        }
        "the resource is already assigned to that task" => ("Resurss šim uzdevumam jau ir piešķirts", "Ресурс уже назначен на эту задачу"),
        _ => return None,
    };
    Some(match lang {
        Lang::Latvian => text.0,
        Lang::Russian => text.1,
        Lang::English | Lang::Pseudo => return None,
    })
}

/// Whole-sentence translations for report reasons added by the CSV/resource/calendar paths.
/// Keeping this as exact matching is intentional: an unknown reason must remain a complete
/// English sentence instead of becoming a Latvian/Russian-English mixture.
fn more_fixed_import_why(why: &str, lang: Lang) -> Option<&'static str> {
    let text = match why {
        "auto-scheduled with usable leaf Start dates pinned and duration adjusted to Finish; milestones stay milestones. Dates before the project start, non-working days, missing dates, assignment work and calendars may limit preservation" => {
            (
                "Plānošana automātiski pielāgota nolasāmiem apakšuzdevumu sākuma un beigu datumiem; atskaites punkti saglabāti. Saglabāšanu var ierobežot datumi pirms projekta sākuma, brīvdienas, trūkstoši datumi, piešķīrumu darbs un kalendāri",
                "Планирование автоматически подстроено под читаемые даты начала и окончания обычных задач; вехи сохранены. Сохранение могут ограничить даты до начала проекта, нерабочие дни, отсутствующие даты, работа назначений и календари",
            )
        }
        "a later Start in the file is kept as Start No Earlier Than for a leaf with no predecessors; successors follow it" => (
            "Faila vēlākais sākums tiek saglabāts kā “Sākt ne agrāk par” uzdevumam bez priekšgājējiem; nākamie uzdevumi seko tam",
            "Более позднее начало из файла сохранено как «Начать не ранее» для работы без предшественников; последующие работы следуют за ней",
        ),
        "elapsed, a percentage, negative, unreadable or longer than ProjectCraft holds; read as working time within 0 to 100,000 days (an elapsed span as the same number of working units, a percentage or an unreadable one as none)" => {
            (
                "Nobīde bija kalendāra ilgums, procenti, negatīva, nenolasāma vai pārāk liela; tā nolasīta kā darba laiks no 0 līdz 100 000 dienām (kalendāra ilgums pārvērsts darba vienībās, procenti un nenolasāma vērtība nozīmē 0)",
                "Запаздывание было календарным, процентным, отрицательным, нечитаемым или слишком большим; оно прочитано как рабочее время от 0 до 100 000 дней (календарный промежуток переведён в рабочие единицы, процентное и нечитаемое значение принято за 0)",
            )
        }
        "out of range (a day of 1 to 24 hours, a week of 1 to 168, a month of 1 to 31 days); 8, 40 and 20 used" => (
            "Vērtība ir ārpus diapazona (diena: 1–24 stundas, nedēļa: 1–168 stundas, mēnesis: 1–31 diena); izmantotas vērtības 8, 40 un 20",
            "Значение вне диапазона (день: 1–24 часа, неделя: 1–168 часов, месяц: 1–31 день); взяты значения 8, 40 и 20",
        ),
        "the file names no project calendar it holds; the Standard week is used (Monday to Friday, 8:00–12:00 and 13:00–17:00)" => (
            "Failā nav norādīts projekta kalendārs; izmantota parastā nedēļa (no pirmdienas līdz piektdienai, 8:00–12:00 un 13:00–17:00)",
            "В файле не указан календарь проекта; используется обычная неделя (с понедельника по пятницу, 8:00–12:00 и 13:00–17:00)",
        ),
        "their dates, recurrence or working times can't be read; those days follow the working week" => (
            "Nevar nolasīt datumus, atkārtošanos vai darba laikus; šīs dienas seko darba nedēļai",
            "Не читаются даты, повторение или рабочее время; эти дни следуют рабочей неделе",
        ),
        "these recurring exceptions run too long to work out; their days follow the working week" => (
            "Šie atkārtotie izņēmumi ir pārāk gari, lai tos aprēķinātu; to dienas seko darba nedēļai",
            "Эти повторяющиеся исключения слишком длинные для расчёта; их дни следуют рабочей неделе",
        ),
        "the file's resource calendars hold more exception days than ProjectCraft takes in one import; these resources' own exceptions are dropped" => {
            (
                "Faila resursu kalendāros ir vairāk izņēmuma dienu, nekā var importēt vienā reizē; šo resursu izņēmumi atmesti",
                "В календарях ресурсов файла больше дней-исключений, чем можно импортировать за один раз; собственные исключения этих ресурсов удалены",
            )
        }
        "ProjectCraft holds one set of rates per resource (table A); this table's rates are dropped" => (
            "Katram resursam var saglabāt tikai vienu likmju kopu (A tabulu); šīs tabulas likmes atmestas",
            "Для каждого ресурса можно хранить только один набор ставок (таблицу A); ставки этой таблицы удалены",
        ),
        "empty, used twice (in any case) or holding [ ] or a comma, which separate names in the Resource Names column; made unique, with ( ) and ; instead" => {
            (
                "Nosaukums ir tukšs, atkārtojas vai satur [ ], komatu, kas atdala vārdus resursu kolonnā; izveidots unikāls nosaukums ar ( ) un ;",
                "Название пустое, повторяется или содержит [ ] либо запятую, которые разделяют имена в столбце ресурсов; создано уникальное имя с ( ) и ;",
            )
        }
        "the type code isn't one of Project's (0 material, 1 work, 2 cost); a work resource" => (
            "Resursa tipa kods nav 0 (materiāls), 1 (darbs) vai 2 (izmaksas); izmantots darba resurss",
            "Код типа ресурса не 0 (материал), 1 (работа) или 2 (затраты); выбран рабочий ресурс",
        ),
        "unreadable or outside 0% to 10,000%; brought within it (100% if unreadable)" => (
            "Vērtību nevar nolasīt vai tā nav no 0% līdz 10 000%; izmantota pieļaujamā vērtība (100%, ja nolasīt nevar)",
            "Значение не читается или не входит в диапазон от 0% до 10 000%; взято допустимое значение (100%, если прочитать нельзя)",
        ),
        "the code isn't one of Project's (1 start, 2 end, 3 prorated); Prorated used" => (
            "Kods nav 1 (sākums), 2 (beigas) vai 3 (proporcionāli); izmantota proporcionāla uzkrāšana",
            "Код не 1 (начало), 2 (окончание) или 3 (пропорционально); выбрано пропорциональное начисление",
        ),
        "the resource's calendar is based on another base calendar than the project's; that calendar's working week is copied (not its exceptions) and the rest follows the project calendar" => {
            (
                "Resursa kalendāra pamatā ir cits bāzes kalendārs; tā darba nedēļa pārkopēta bez izņēmumiem, bet pārējais seko projekta kalendāram",
                "Календарь ресурса основан на другом базовом календаре; его рабочая неделя скопирована без исключений, остальное следует календарю проекта",
            )
        }
        "the calendar the resource names isn't in the file; the resource follows the project calendar" => (
            "Resursa norādītais kalendārs nav failā; resurss seko projekta kalendāram",
            "Указанного для ресурса календаря нет в файле; ресурс следует календарю проекта",
        ),
        "the resource's calendar has no working weekday; it is scheduled on the project calendar" => (
            "Resursa kalendārā nav nevienas darba dienas; resurss tiek plānots pēc projekta kalendāra",
            "В календаре ресурса нет рабочего дня недели; ресурс планируется по календарю проекта",
        ),
        "the resource's rates change on later dates; ProjectCraft holds one set, the resource's current rates" => (
            "Resursa likmes vēlāk mainās; saglabāta viena kopa — pašreizējās likmes",
            "Ставки ресурса меняются позже; сохранён один набор — текущие ставки ресурса",
        ),
        "availability that changes over time; ProjectCraft holds one Max Units for all time" => (
            "Pieejamība laika gaitā mainās; visam laikam saglabātas vienas maksimālās vienības",
            "Доступность меняется со временем; на всё время сохранены одни максимальные единицы",
        ),
        "e-mail addresses, notes, hyperlinks, codes and accounts; ProjectCraft holds no contact details" => (
            "E-pasta adreses, piezīmes, hipersaites, kodi un konti netiek importēti; kontaktinformācija netiek glabāta",
            "Адреса электронной почты, примечания, гиперссылки, коды и учётные записи не импортированы; контактные данные не поддерживаются",
        ),
        "ProjectCraft spreads an assignment's work evenly over its duration; made flat (Project stretches a contoured assignment, so it may now finish sooner)" => {
            (
                "Piešķīruma darbs vienmērīgi sadalīts pa ilgumu; izmantots vienmērīgs profils (iepriekš profilēts darbs var beigties agrāk)",
                "Работа назначения равномерно распределена по длительности; выбран ровный профиль (поэтому ранее профилированная работа может закончиться раньше)",
            )
        }
        "unreadable, negative or past what ProjectCraft holds (10,000% of a work resource, a million of a material); brought within it" => (
            "Vērtība nav nolasāma, ir negatīva vai pārsniedz limitu (10 000% darba resursam, miljons materiālam); izmantota pieļaujamā vērtība",
            "Значение не читается, отрицательное или превышает предел (10 000% для рабочего ресурса, миллион для материала); взято допустимое значение",
        ),
        "unreadable, negative or longer than ProjectCraft holds; brought within it" => (
            "Vērtību nevar nolasīt, tā ir negatīva vai pārāk liela; izmantota pieļaujamā vērtība",
            "Значение не читается, отрицательное или слишком большое; взято допустимое значение",
        ),
        "negative, unreadable or larger than ProjectCraft holds; 0 or the largest amount used" => (
            "Summa ir negatīva, nenolasāma vai pārāk liela; izmantota 0 vai lielākā pieļaujamā summa",
            "Сумма отрицательная, нечитаемая или слишком большая; взято 0 или максимальное допустимое значение",
        ),
        "costed at the resource's own rates (table A), the only ones ProjectCraft holds" => (
            "Izmaksas aprēķinātas pēc resursa likmēm (A tabulas), jo tiek glabāta tikai šī kopa",
            "Затраты рассчитаны по ставкам ресурса (таблице A), так как поддерживается только этот набор",
        ),
        "a material used at a rate over the task's duration; read as a fixed quantity of the file's units" => (
            "Materiāls bija norādīts kā patēriņa likme; nolasīts kā fiksēts daudzums faila vienībās",
            "Материал был указан как норма расхода; он прочитан как фиксированное количество в единицах файла",
        ),
        "accrued at the start or end; ProjectCraft holds when costs accrue for tracking, which comes later, and keeps the fixed cost" => (
            "Izmaksas uzkrājas sākumā vai beigās; uzkrāšanas brīdis būs pieejams vēlāk, bet fiksētās izmaksas saglabātas",
            "Затраты начисляются в начале или конце; выбор момента начисления появится позже, фиксированные затраты сохранены",
        ),
        "to the project summary task, which ProjectCraft rolls up itself" => (
            "Piešķīrums attiecas uz projekta kopsavilkumu, ko programma izveido pati",
            "Назначение относится к сводке проекта, которую программа создаёт сама",
        ),
        "its task isn't in the file, or was a blank row" => {
            ("Uzdevuma nav failā vai tas bija tukšā rindā", "Задачи нет в файле или это была пустая строка")
        }
        "its resource isn't in the file, or was left out" => ("Resursa nav failā vai tas tika atmests", "Ресурса нет в файле или он был удалён"),
        "the resource is already assigned to that task" => ("Resurss šim uzdevumam jau ir piešķirts", "Ресурс уже назначен на эту задачу"),
        "a quoted cell runs to the end of the file; it is read as ending there" => (
            "Pēdiņās ievietota šūna turpinās līdz faila beigām; tā nolasīta kā pabeigta faila beigās",
            "Кавычки в ячейке продолжаются до конца файла; ячейка считается завершённой в конце файла",
        ),
        "ProjectCraft has no blank rows; they still count for Predecessors" => (
            "Programmā nav tukšu rindu; tās tomēr tiek skaitītas priekšgājēju rindām",
            "В программе нет пустых строк; при этом они учитываются в строках предшественников",
        ),
        "unreadable (a number with m, h, d, w or mo; elapsed durations aren't supported yet); 1 day used" => (
            "Ilgumu nevar nolasīt (vajadzīgs skaitlis ar m, h, d, w vai mo; kalendāra ilgumi vēl netiek atbalstīti); izmantota 1 diena",
            "Длительность не читается (нужно число с m, h, d, w или mo; календарные длительности пока не поддерживаются); взят 1 день",
        ),
        "unreadable (row numbers, each with an optional type and lag: 3, 5SS+2d); the task has no links" => (
            "Priekšgājējus nevar nolasīt (rindu numuri ar neobligātu tipu un nobīdi: 3, 5SS+2d); uzdevumam nav saišu",
            "Предшественники не читаются (номера строк с необязательными типом и запаздыванием: 3, 5SS+2d); у задачи нет связей",
        ),
        "a predecessor row that isn't a task; that link is dropped" => {
            ("Priekšgājēja rinda nav uzdevums; saite atmesta", "Строка предшественника не является задачей; связь удалена")
        }
        "more resources or assignments than a project holds; the task has no resources" => (
            "Resursu vai piešķīrumu ir vairāk, nekā projektā atļauts; uzdevumam nav resursu",
            "Ресурсов или назначений больше, чем допускает проект; у задачи нет ресурсов",
        ),
        "unreadable; As Soon As Possible used" => {
            ("Ierobežojuma tipu nevar nolasīt; izmantots iestatījums “Pēc iespējas ātrāk”", "Тип ограничения не читается; выбрано «Как можно скорее»")
        }
        "the constraint needs a date and the file gives none; As Soon As Possible used" => (
            "Ierobežojumam vajag datumu, bet failā tā nav; izmantots iestatījums “Pēc iespējas ātrāk”",
            "Для ограничения нужна дата, но в файле её нет; выбрано «Как можно скорее»",
        ),
        "ProjectCraft holds a constraint to the day: a start constraint starts at the day's first working minute and a finish constraint ends at its last, so the file's time of day is left and the task's dates may differ from the file's" => {
            (
                "Ierobežojums tiek piemērots visai dienai: sākuma ierobežojums sākas dienas pirmajā darba minūtē, bet beigu ierobežojums beidzas pēdējā; faila laiks netiek izmantots, tāpēc uzdevuma datumi var atšķirties",
                "Ограничение применяется ко всему дню: ограничение начала начинается в первую рабочую минуту, а ограничение окончания заканчивается в последнюю; время из файла не используется, поэтому даты задачи могут отличаться",
            )
        }
        "unreadable (dates are read as YYYY-MM-DD); As Soon As Possible used" => (
            "Datumu nevar nolasīt (vajadzīgs formāts GGGG-MM-DD); izmantots iestatījums “Pēc iespējas ātrāk”",
            "Дата не читается (нужен формат ГГГГ-ММ-ДД); выбрано «Как можно скорее»",
        ),
        "no Constraint Type goes with it; As Soon As Possible used" => (
            "Norādīts datums bez ierobežojuma tipa; izmantots iestatījums “Pēc iespējas ātrāk”",
            "Дата указана без типа ограничения; выбрано «Как можно скорее»",
        ),
        "unreadable (dates are read as YYYY-MM-DD); the task has no deadline" => (
            "Termiņu nevar nolasīt (vajadzīgs formāts GGGG-MM-DD); uzdevumam termiņš nav iestatīts",
            "Срок не читается (нужен формат ГГГГ-ММ-ДД); у задачи нет срока",
        ),
        "unreadable (an amount in the project's currency, such as £1,250.00); no fixed cost" => (
            "Fiksētās izmaksas nevar nolasīt (vajadzīga summa projekta valūtā, piemēram, £1 250,00); fiksētu izmaksu nav",
            "Фиксированные затраты не читаются (нужна сумма в валюте проекта, например £1 250,00); фиксированных затрат нет",
        ),
        "unreadable (Fixed Units, Fixed Duration or Fixed Work); the project's default type used" => (
            "Tipu nevar nolasīt (vajadzīgs “Fiksētas vienības”, “Fiksēts ilgums” vai “Fiksēts darbs”); izmantots projekta noklusējums",
            "Тип не читается (нужен «Фиксированные единицы», «Фиксированная длительность» или «Фиксированный объём»); взят тип проекта по умолчанию",
        ),
        "unreadable (Yes or No); the project's default used" => (
            "Vērtību nevar nolasīt (vajadzīgs “Jā” vai “Nē”); izmantots projekta noklusējums",
            "Значение не читается (нужно «Да» или «Нет»); взято значение проекта по умолчанию",
        ),
        "unreadable or out of range (0 to 1000); 500 used" => (
            "Prioritāti nevar nolasīt vai tā nav no 0 līdz 1000; izmantota 500",
            "Приоритет не читается или не входит в диапазон от 0 до 1000; взято 500",
        ),
        "unreadable (a duration such as 2d); no delay" => (
            "Aizkavi nevar nolasīt (vajadzīgs ilgums, piemēram, 2d); aizkaves nav",
            "Задержка не читается (нужна длительность, например 2d); задержки нет",
        ),
        "a summary's Type, Effort Driven and Leveling Delay follow its subtasks; the file's are not used" => (
            "Kopsavilkuma tipam, atkarībai no darba apjoma un izlīdzināšanas aizkavei seko apakšuzdevumi; faila vērtības netiek izmantotas",
            "Тип сводной задачи, зависимость от объёма работы и задержка выравнивания определяются подзадачами; значения из файла не используются",
        ),
        "a cell without a heading isn't read" => ("Šūna bez virsraksta netiek nolasīta", "Ячейка без заголовка не читается"),
        "a column without a heading isn't read" => ("Kolonna bez virsraksta netiek nolasīta", "Столбец без заголовка не читается"),
        "ProjectCraft doesn't read this column from CSV yet" => ("Programma šo CSV kolonnu vēl nelasa", "Программа пока не читает этот столбец CSV"),
        "the same column again; the first is read" => {
            ("Šī kolonna atkārtojas; nolasīta pirmā kolonna", "Этот столбец указан повторно; прочитан первый")
        }
        "a task takes at most 1,000 resources" => ("Uzdevumam var būt ne vairāk kā 1 000 resursu", "У задачи может быть не более 1 000 ресурсов"),
        "a resource is already assigned to that task" => ("Resurss šim uzdevumam jau ir piešķirts", "Ресурс уже назначен на эту задачу"),
        "ProjectCraft holds a task's duration as its longest assignment's (work ÷ units, worked on the resource's calendar); worked out from the file's work and units" => {
            (
                "Uzdevuma ilgums ir garākā piešķīruma ilgums (darbs ÷ vienības pēc resursa kalendāra); aprēķināts no faila darba un vienībām",
                "Длительность задачи взята как длительность самого длинного назначения (работа ÷ единицы по календарю ресурса); рассчитана по работе и единицам из файла",
            )
        }
        "the file holds more than 1,000,000 links; the rest are dropped" => {
            ("Failā ir vairāk nekā 1 000 000 saišu; pārējās atmestas", "В файле больше 1 000 000 связей; остальные удалены")
        }
        "converted to working time, as the lags before them" => {
            ("Pārvērstas darba laikā, tāpat kā iepriekšējās nobīdes", "Переведены в рабочее время, как и предыдущие запаздывания")
        }
        "converted to working time from their predecessors' durations, as the lags before them" => (
            "Pārvērstas darba laikā pēc priekšgājēju ilguma, tāpat kā iepriekšējās nobīdes",
            "Переведены в рабочее время по длительности предшественников, как и предыдущие запаздывания",
        ),
        "ProjectCraft couldn't schedule the project to compare its dates: no task 0" => (
            "Programma nevarēja aprēķināt projekta datumus salīdzināšanai: nav uzdevuma 0",
            "Не удалось рассчитать даты проекта для сравнения: нет задачи 0",
        ),
        _ => return None,
    };
    Some(match lang {
        Lang::Latvian => text.0,
        Lang::Russian => text.1,
        Lang::English | Lang::Pseudo => return None,
    })
}

/// Turn ISO dates in a translated report sentence into the local day-first form.
fn local_dates(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let valid = i + 10 <= bytes.len()
            && bytes.get(i..i + 4).is_some_and(|x| x.iter().all(u8::is_ascii_digit))
            && bytes.get(i + 4) == Some(&b'-')
            && bytes.get(i + 5..i + 7).is_some_and(|x| x.iter().all(u8::is_ascii_digit))
            && bytes.get(i + 7) == Some(&b'-')
            && bytes.get(i + 8..i + 10).is_some_and(|x| x.iter().all(u8::is_ascii_digit));
        if valid {
            let y = text.get(i..i + 4).and_then(|x| x.parse().ok());
            let m = text.get(i + 5..i + 7).and_then(|x| x.parse().ok());
            let d = text.get(i + 8..i + 10).and_then(|x| x.parse().ok());
            if let (Some(y), Some(m), Some(d)) = (y, m, d)
                && projectcraft_engine::time::Date::from_ymd(y, m, d).is_some()
            {
                out.push_str(&format!("{d:02}.{m:02}.{y:04}"));
                i += 10;
                continue;
            }
        }
        let Some(ch) = text[i..].chars().next() else { break };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::Latvian, Lang::English, Lang::Russian];

    pub const fn code(self) -> &'static str {
        match self {
            Lang::Latvian => "LV",
            Lang::English => "EN",
            Lang::Russian => "RU",
            Lang::Pseudo => "PS",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Lang::Latvian => "Latviešu",
            Lang::English => "English",
            Lang::Russian => "Русский",
            Lang::Pseudo => "Pseudo",
        }
    }
}

/// Latvian catalog. The Plan view deliberately uses short, ordinary words so it stays readable
/// at the same width as English and the diacritics remain visible in egui's bundled font.
fn latvian(s: &str) -> &str {
    match s {
        "Duration" => "Ilgums",
        "Predecessors" => "Priekšgājēji",
        "Cost" => "Izmaksas",
        "Deadline" => "Termiņš",
        "Type" => "Veids",
        "Effort Driven" => "Atkarīgs no darba",
        "Priority" => "Prioritāte",
        "Leveling Delay" => "Izlīdzināšanas aizture",
        "File" => "Fails",
        "Language" => "Valoda",
        "+ Column" => "+ Kolonna",
        "Planned finish" => "Plānotās beigas",
        "Late, days" => "Kavēts, dienas",
        "Collapse all" => "Sakļaut visu",
        "Expand all" => "Izvērst visu",
        "Hide every stage's tasks" => "Paslēpt visu posmu uzdevumus",
        "Show every task" => "Rādīt visus uzdevumus",
        "Remember the plan" => "Atcerēties plānu",
        "Forget" => "Aizmirst",
        "Replace the saved original plan?" => "Aizstāt saglabāto sākotnējo plānu?",
        "Replace" => "Aizstāt",
        "Click the header to rename or delete this column" => "Noklikšķiniet uz virsraksta, lai pārdēvētu vai dzēstu kolonnu",
        "Save the current dates and costs as the original plan" => "Saglabāt pašreizējos datumus un izmaksas kā sākotnējo plānu",
        "Remove the original plan" => "Noņemt sākotnējo plānu",
        "Total estimate: {estimate} · Accounting: {accounting} · Total with people: {total}{difference}" => {
            "Kopējā tāme: {estimate} · Uzskaite: {accounting} · Kopā ar cilvēkiem: {total}{difference}"
        }
        "Total estimate: {estimate}" => "Kopējā tāme: {estimate}",
        "Accounting: {accounting}" => "Uzskaite: {accounting}",
        "Total with people: {total}" => "Kopā ar cilvēkiem: {total}",
        "Cost vs plan: {difference}" => "Izmaksu starpība pret plānu: {difference}",
        "% Complete" => "% pabeigts",
        "Currency" => "Valūta",
        "Add Column" => "Pievienot kolonnu",
        "Custom Column" => "Pielāgota kolonna",
        "Column name" => "Kolonnas nosaukums",
        "Rename or delete this column" => "Pārdēvēt vai dzēst šo kolonnu",
        "Add a text column to the Plan" => "Pievienot teksta kolonnu plānam",
        "Delete this column and all its task values?" => "Dzēst šo kolonnu un visas tās vērtības?",
        "Type a whole percent from 0 to 100." => "Ievadiet veselu skaitli no 0 līdz 100.",
        ". Some custom columns were not written: all Text1–Text30 fields are already in use" => {
            ". Dažas pielāgotās kolonnas netika ierakstītas: visi Text1–Text30 lauki jau tiek izmantoti"
        }
        ". Some edited custom values could not be converted; their original MSPDI values were kept" => {
            ". Dažas rediģētās pielāgoto lauku vērtības nevarēja pārveidot; saglabātas sākotnējās MSPDI vērtības"
        }
        ". Percent complete is not in the CSV copy" => ". Pabeigtības procents nav CSV kopijā",
        ". Accounting is not in the copy: only a ProjectCraft project keeps it" => ". Uzskaite nav kopijā: to saglabā tikai ProjectCraft projekts",
        "/hr" => "/st",
        "A summary task is scheduled as Fixed Duration and is never effort-driven" => {
            "Kopsavilkuma uzdevumu plāno ar fiksētu ilgumu, un tas nekad nav piepūles vadīts"
        }
        "A summary task's duration is rolled up from its subtasks" => "Kopsavilkuma uzdevuma ilgumu aprēķina no apakšuzdevumiem",
        "Add Exception" => "Pievienot izņēmumu",
        "Add Times" => "Pievienot laikus",
        "Always shown" => "Vienmēr redzams",
        "Choose…" => "Izvēlēties…",
        "Columns" => "Kolonnas",
        "Plan columns" => "Plāna kolonnas",
        "Default task type" => "Noklusējuma uzdevuma tips",
        "Exception hours" => "Izņēmuma stundas",
        "Exceptions" => "Izņēmumi",
        "File name:" => "Faila nosaukums:",
        "Fixed Work tasks are always effort driven" => "Uzdevumi ar fiksētu darbu vienmēr ir piepūles vadīti",
        "Fixed cost" => "Fiksētās izmaksas",
        "For calendar" => "Kalendārs",
        "From" => "No",
        "Home" => "Sākums",
        "Home folder" => "Sākuma mape",
        "Import Report" => "Importa pārskats",
        "Reading the file…" => "Lasa failu…",
        "Please wait" => "Lūdzu, uzgaidiet",
        "New tasks" => "Jauni uzdevumi",
        "New tasks are effort driven" => "Jauni uzdevumi ir piepūles vadīti",
        "Non-working" => "Nestrādājošs",
        "Overallocated: a resource on this task has more work than its Max Units allow on a day it works on it." => {
            "Pārslogots: resursam šajā uzdevumā darba dienā ir vairāk darba nekā atļauj maksimālās vienības."
        }
        "Project start" => "Projekta sākums",
        "Recover unsaved changes?" => "Atjaunot nesaglabātās izmaiņas?",
        "Remove" => "Noņemt",
        "Resize task sheet" => "Mainīt uzdevumu lapas izmēru",
        "Resource Name" => "Resursa nosaukums",
        "Restore" => "Atjaunot",
        "Restored unsaved changes" => "Nesaglabātās izmaiņas atjaunotas",
        "Result" => "Rezultāts",
        "Converted" => "Pārveidots",
        "Dropped" => "Atmests",
        "Kept for export" => "Saglabāts eksportam",
        "Not yet imported" => "Vēl nav importēts",
        "Dates differ" => "Datumi atšķiras",
        "Save As" => "Saglabāt kā",
        "Save changes?" => "Saglabāt izmaiņas?",
        "Show All" => "Rādīt visu",
        "Show assignment units as a" => "Rādīt piešķīrumu vienības kā",
        "Subtasks" => "Apakšuzdevumi",
        "Take away every levelling delay" => "Noņemt visas izlīdzināšanas aizkaves",
        "Task: {name}" => "Uzdevums: {name}",
        "To" => "Līdz",
        "Total" => "Kopā",
        "Today" => "Šodien",
        "Untitled" => "Nenosaukts",
        "Up" => "Augšup",
        "Up one level" => "Vienu līmeni augšup",
        "Use Project Times" => "Lietot projekta laikus",
        "Where" => "Kur",
        "Why" => "Kāpēc",
        "Work" => "Darbs",
        "Working" => "Strādājošs",
        "Working times for" => "Darba laiki",
        "YYYY-MM-DD" => "GGGG-MM-DD",
        "You can undo this." => "To var atsaukt.",
        "Zoom" => "Tālummaiņa",
        "as the project calendar" => "kā projekta kalendārs",
        "its own" => "savs",
        "{count} tasks selected: Assign and Remove act on all of them." => "Atlasīti {count} uzdevumi: Piešķirt un Noņemt darbojas ar visiem.",
        "{names}: no working weekday on their own calendar, so scheduled on the project calendar" => {
            "{names}: savā kalendārā nav darba dienu, tāpēc plānoti projekta kalendārā"
        }
        "Project" => "Projekts",
        "View" => "Skats",
        "Resource" => "Resursi",
        "Open" => "Atvērt",
        "Open…" => "Atvērt…",
        "Open Recent" => "Nesenie faili",
        "Save" => "Saglabāt",
        "Save As…" => "Saglabāt kā…",
        "Export" => "Eksportēt",
        "Cancel" => "Atcelt",
        "Close" => "Aizvērt",
        "All columns" => "Visas kolonnas",
        "Scale" => "Mērogs",
        "Type the date as DD.MM.YYYY" => "Ievadiet datumu DD.MM.GGGG formātā",
        "The finish can't be before the start" => "Beigas nevar būt pirms sākuma",
        "That is not a working day: the task ends on the working day before" => "Tā nav darba diena: darbs beidzas iepriekšējā darba dienā",
        "Type an amount in the project's currency" => "Ievadiet summu projekta valūtā",
        "New task" => "Jauns uzdevums",
        "Jan" => "janv.",
        "Feb" => "febr.",
        "Mar" => "marts",
        "Apr" => "apr.",
        "May" => "maijs",
        "Jun" => "jūn.",
        "Jul" => "jūl.",
        "Aug" => "aug.",
        "Sep" => "sept.",
        "Oct" => "okt.",
        "Nov" => "nov.",
        "Dec" => "dec.",
        "Starts {start}: a link or a non-working day puts it there." => "Sākums {start}: saite vai nestrādājoša diena to nosaka.",
        "Starts {start}: the project starts {project}. Change that in Project › Options." => {
            "Sākums {start}: projekts sākas {project}. Mainiet sadaļā Projekts › Iestatījumi."
        }
        "Saved {path}" => "Saglabāts: {path}",
        "Opened {path}" => "Atvērts: {path}",
        "Imported {path} as a new project; Save keeps it as a ProjectCraft project" => {
            "Fails {path} importēts kā jauns projekts; saglabāšana to patur kā ProjectCraft projektu"
        }
        "Apply" => "Lietot",
        "Don't Save" => "Nesaglabāt",
        "Undo" => "Atsaukt",
        "Redo" => "Atkārtot",
        "New Task" => "Jauns uzdevums",
        "New Resource" => "Jauns resurss",
        "Assign Resources…" => "Piešķirt resursus…",
        "Assign Resources" => "Piešķirt resursus",
        "Assign" => "Piešķirt",
        "Gantt Chart" => "Ganta diagramma",
        "Resource Sheet" => "Cilvēki",
        "Resource Usage" => "Noslodze",
        "Change Working Time…" => "Mainīt darba laiku…",
        "Options…" => "Iestatījumi…",
        "Columns…" => "Kolonnas…",
        "Level All" => "Izlīdzināt visu",
        "Clear Leveling" => "Notīrīt izlīdzināšanu",
        "Zoom In" => "Tuvināt",
        "Zoom Out" => "Tālināt",
        "Timescale" => "Laika skala",
        "Days" => "Dienas",
        "Weeks" => "Nedēļas",
        "Months" => "Mēneši",
        "Plan" => "Plāns",
        "More" => "Vairāk",
        "Task Name" => "Uzdevums",
        "Resource Names" => "Atbildīgais",
        "Start" => "Sākums",
        "Finish" => "Beigas",
        "Fixed Cost" => "Tāme",
        "Accounting" => "Grāmatvedība",
        "ID" => "Nr.",
        "Done" => "Pabeigts",
        "Add new task" => "+ Pievienot uzdevumu",
        "Subtask" => "Apakšuzdevums",
        "Outdent" => "Pa kreisi",
        "Link" => "Saistīt",
        "Unlink" => "Noņemt saiti",
        "Delete" => "Dzēst",
        "Start date" => "Sākuma datums",
        "Finish date" => "Beigu datums",
        "Date" => "Datums",
        "Project calendar" => "Projekta kalendārs",
        "Working days" => "Darba dienas",
        "Project Options" => "Projekta iestatījumi",
        "Change Working Time" => "Mainīt darba laiku",
        "Total estimate: {estimate} · Accounting: {accounting} · Total with people: {total}" => {
            "Kopējā tāme: {estimate} · Grāmatvedība: {accounting} · Kopā ar resursiem: {total}"
        }
        "A summary task is rolled up from its subtasks and cannot be edited" => {
            "Kopsavilkuma uzdevumu aprēķina no apakšuzdevumiem, un to nevar rediģēt"
        }
        "The date is not a working day; the calendar will schedule it on a working day" => {
            "Datums nav darba diena; kalendārs ieplānos darbu darba dienā"
        }
        "Start {start} · Finish {finish} · Cost {cost}" => "Sākums {start} · Beigas {finish} · Izmaksas {cost}",
        "Can't schedule: {error}" => "Nevar izveidot grafiku: {error}",
        ". Done marks and Accounting are not in the copy: only a ProjectCraft project keeps them" => {
            ". Pabeigtības atzīmes un uzskaite nav kopijā: tās saglabā tikai ProjectCraft projekts"
        }
        "{name} is assigned to {count} task(s). Deleting it removes those assignments." => {
            "{name} ir piešķirts {count} uzdevumam(-iem). Dzēšot to, piešķīrumi tiks noņemti."
        }
        "The {n} resources selected are assigned to {count} task(s). Deleting them removes those assignments." => {
            "Atlasītie {n} resursi ir piešķirti {count} uzdevumam(-iem). Dzēšot tos, piešķīrumi tiks noņemti."
        }
        "Delete Resource" => "Dzēst resursu",
        "Change Resource Type" => "Mainīt resursa tipu",
        "{name} is assigned to {count} task(s). Making it a {type} resource removes those assignments." => {
            "{name} ir piešķirts {count} uzdevumam(-iem). Mainot resursa tipu uz {type}, piešķīrumi tiks noņemti."
        }
        "Change Type" => "Mainīt tipu",
        "No resources yet. Press Insert or New Resource to add one." => {
            "Vēl nav resursu. Nospiediet Insert vai Jauns resurss, lai pievienotu resursu."
        }
        "Doesn't apply to a {type} resource" => "Neattiecas uz {type} resursu",
        "Overallocated: more work on some days than Max Units allow on this resource's calendar (see Resource Usage)" => {
            "Pārslogots: dažās dienās darba ir vairāk, nekā šī resursa kalendārā atļauj maksimālās vienības (skatiet Resursu lietojumu)"
        }
        "Autosaved {path}" => "Automātiski saglabāts: {path}",
        "Couldn't autosave: {error}" => "Nevarēja automātiski saglabāt: {error}",
        "Couldn't write the recovery copy: {error}" => "Nevarēja ierakstīt atkopšanas kopiju: {error}",
        "Couldn't restore: {error}" => "Nevarēja atjaunot: {error}",
        "Couldn't delete the recovery copy: {error}" => "Nevarēja dzēst atkopšanas kopiju: {error}",
        "ProjectCraft closed before changes to {name} were saved. A recovery copy of them was kept." => {
            "ProjectCraft aizvērās, pirms {name} izmaiņas tika saglabātas. To atkopšanas kopija tika paturēta."
        }
        "Restore opens them as unsaved changes. Discard deletes the recovery copy." => {
            "Atjaunot atver tās kā nesaglabātas izmaiņas. Izmest dzēš atkopšanas kopiju."
        }
        "Discard" => "Izmest",
        "Autosave" => "Automātiskā saglabāšana",
        "Save the file every 2 minutes while it has unsaved changes" => "Saglabāt failu ik pēc 2 minūtēm, kamēr ir nesaglabātas izmaiņas",
        "No resources yet. Add them in the Resource Sheet." => "Vēl nav resursu. Pievienojiet tos Resursu lapā.",
        "Overallocated: red days have more work than Max Units allow on this resource's calendar" => {
            "Pārslogots: sarkanajās dienās darba ir vairāk, nekā šī resursa kalendārā atļauj maksimālās vienības"
        }
        "Enter times as H:MM, such as 8:00 or 17:30." => "Ievadiet laiku H:MM formātā, piemēram, 8:00 vai 17:30.",
        "Each working time must end after it starts." => "Katram darba laikam jābeidzas pēc tā sākuma.",
        "Working times must be in order and must not overlap." => "Darba laikiem jābūt secīgiem, un tie nedrīkst pārklāties.",
        "Assign resources to the selected tasks (Alt+F10)" => "Piešķirt resursus atlasītajiem uzdevumiem (Alt+F10)",
        "Type Fixed Units, Fixed Duration or Fixed Work." => "Ievadiet Fiksētas vienības, Fiksēts ilgums vai Fiksēts darbs.",
        "Type Yes or No." => "Ievadiet Jā vai Nē.",
        "Type a priority from 0 to 1000." => "Ievadiet prioritāti no 0 līdz 1000.",
        "Delay tasks until no resource is overallocated, day by day" => "Atlikt uzdevumus pa dienām, līdz neviens resurss nav pārslogots",
        "Show or hide the task sheet's columns" => "Rādīt vai slēpt uzdevumu lapas kolonnas",
        "The task sheet's columns; saved with the project" => "Uzdevumu lapas kolonnas; saglabātas kopā ar projektu",
        "Based on the project calendar: only what differs is its own." => "Balstīts uz projekta kalendāru: atšķiras tikai savējais.",
        "Non-working: add working times to work this day." => "Nestrādājošs: pievienojiet darba laikus, lai šajā dienā strādātu.",
        "Delete these working times" => "Dzēst šos darba laikus",
        "This weekday follows the project calendar again" => "Šī nedēļas diena atkal seko projekta kalendāram",
        "The project calendar's exceptions apply too, except on a day with one of its own." => {
            "Attiecas arī projekta kalendāra izņēmumi, izņemot dienu ar pašas izņēmumu."
        }
        "None: every day follows its weekday." => "Nav: katra diena seko savai nedēļas dienai.",
        "Blank: the default hours" => "Tukšs: noklusējuma stundas",
        "Levelling delays a summary task's subtasks, never the summary" => {
            "Izlīdzināšana atliek kopsavilkuma uzdevuma apakšuzdevumus, nekad pašu kopsavilkumu"
        }
        "Constraint conflict: a link can't be honoured, so this task keeps its constraint date and has negative slack." => {
            "Ierobežojuma konflikts: saiti nevar ievērot, tāpēc uzdevums saglabā ierobežojuma datumu un tam ir negatīva rezerve."
        }
        "Missed deadline: this task finishes after its deadline, so it has negative slack." => {
            "Nokavēts termiņš: uzdevums beidzas pēc termiņa, tāpēc tam ir negatīva rezerve."
        }
        "Hours per day must be 1 to 24, in whole minutes (such as 7.5)." => "Stundām dienā jābūt no 1 līdz 24, ar veselām minūtēm (piemēram, 7,5).",
        "Hours per week must be 1 to 168, in whole minutes (such as 37.5)." => {
            "Stundām nedēļā jābūt no 1 līdz 168, ar veselām minūtēm (piemēram, 37,5)."
        }
        "Days per month must be a whole number from 1 to 31." => "Dienām mēnesī jābūt veselam skaitlim no 1 līdz 31.",
        "Currency must be a three-letter ISO code, such as GBP, EUR or USD." => "Valūtai jābūt trīs burtu ISO kodam, piemēram, GBP, EUR vai USD.",
        "Decimal places must be a whole number from 0 to 4." => "Decimālzīmēm jābūt veselam skaitlim no 0 līdz 4.",
        "Converting durations between hours, days, weeks and months; the currency of every amount; how units show" => {
            "Ilgumu pārvēršana starp stundām, dienām, nedēļām un mēnešiem; visu summu valūta; vienību attēlojums"
        }
        "Assignment units" => "Piešķīruma vienības",
        "Half time shows as 50%, full time as 100%." => "Puse laika tiek rādīta kā 50%, pilns laiks kā 100%.",
        "Half time shows as 0.5, full time as 1. Typing 50% still works." => "Puse laika tiek rādīta kā 0,5, pilns laiks kā 1. Var ievadīt arī 50%.",
        "Couldn't save: {path} is a Microsoft Project XML or CSV name; ProjectCraft saves .projectcraft files" => {
            "Nevarēja saglabāt: {path} ir Microsoft Project XML vai CSV nosaukums; ProjectCraft saglabā .projectcraft failus"
        }
        "Couldn't export: {path} is the project's own file" => "Nevarēja eksportēt: {path} ir paša projekta fails",
        "Exported a copy as {format}: {path}" => "Kopija eksportēta kā {format}: {path}",
        "Couldn't export: {error}" => "Nevarēja eksportēt: {error}",
        "Couldn't open: {error}" => "Nevarēja atvērt: {error}",
        "Couldn't import: {error}" => "Nevarēja importēt: {error}",
        "Couldn't remove a temporary file left by an unfinished save" => "Nevarēja noņemt nepabeigtas saglabāšanas atstāto pagaidu failu",
        "Couldn't save: {error}" => "Nevarēja saglabāt: {error}",
        "Do you want to save the changes you made to {name}?" => "Vai saglabāt {name} veiktās izmaiņas?",
        "{name} - ProjectCraft" => "{name} — ProjectCraft",
        "{format}…" => "{format}…",
        "Write a copy for another program; the project stays as it is" => "Ierakstīt kopiju citai programmai; projekts paliek nemainīts",
        "{file}: {tasks} tasks imported as a new, untitled project. ProjectCraft worked out every date; none were taken from the file." => {
            "{file}: {tasks} uzdevumi importēti kā jauns projekts bez nosaukuma. ProjectCraft aprēķināja visus datumus; neviens nav paņemts no faila."
        }
        "Everything in the file was imported." => "Viss failā tika importēts.",
        "Parts of the file converted, dropped, kept for export or not imported yet, and tasks whose dates differ from the file's:" => {
            "Daļa faila pārveidota, atmesta, saglabāta eksportam vai vēl nav importēta, kā arī uzdevumi, kuru datumi atšķiras no faila:"
        }
        "Feature" => "Iespēja",
        "Copy Report" => "Kopēt pārskatu",
        "Copy the report as text" => "Kopēt pārskatu kā tekstu",
        "No resources assigned" => "Nav piešķirtu resursu",
        "No costs" => "Nav izmaksu",
        "Added {name} to the Resource Sheet as a work resource (100% Max Units)." => {
            "{name} pievienots Resursu lapai kā darba resurss (100% maksimālās vienības)."
        }
        "Added {names} to the Resource Sheet as work resources (100% Max Units)." => {
            "{names} pievienoti Resursu lapai kā darba resursi (100% maksimālās vienības)."
        }
        "Select a task to assign resources to." => "Atlasiet uzdevumu, kuram piešķirt resursus.",
        "Units and work shown are for {name}." => "Rādītās vienības un darbs attiecas uz {name}.",
        "No resources yet. Add them in the Resource Sheet, or type a name in the Resource Names column." => {
            "Vēl nav resursu. Pievienojiet tos Resursu lapā vai ievadiet nosaukumu kolonnā Resursu nosaukumi."
        }
        "Assigned to {count} of the {total} selected tasks" => "Piešķirts {count} no {total} atlasītajiem uzdevumiem",
        "Standard rate: {rate}" => "Standarta likme: {rate}",
        "Units: a percentage for people and equipment (50%); for materials a quantity (5 tons) or a rate (2 tons/d)." => {
            "Vienības: cilvēkiem un aprīkojumam procents (50%); materiāliem daudzums (5 tonnas) vai likme (2 tonnas/d)."
        }
        "Units: a decimal for people and equipment (0.5, or 50%); for materials a quantity (5 tons) or a rate (2 tons/d)." => {
            "Vienības: cilvēkiem un aprīkojumam decimālskaitlis (0,5 vai 50%); materiāliem daudzums (5 tonnas) vai likme (2 tonnas/d)."
        }
        "Units: the share of each resource's working time (50% is half its day)." => {
            "Vienības: katra resursa darba laika daļa (50% ir puse tā dienas)."
        }
        "Units: the share of each resource's working time (0.5 is half its day; 50% works too)." => {
            "Vienības: katra resursa darba laika daļa (0,5 ir puse tā dienas; der arī 50%)."
        }
        "Export as {format}" => "Eksportēt kā {format}",
        "{name} wasn't found." => "{name} nav atrasts.",
        "{name} already exists. Choose Save again to replace it." => "{name} jau pastāv. Izvēlieties Saglabāt vēlreiz, lai to aizstātu.",
        "This folder can't be read: {error}" => "Šo mapi nevar nolasīt: {error}",
        "Showing the first {count} items." => "Rāda pirmos {count} vienumus.",
        "No folders or projects here." => "Šeit nav mapju vai projektu.",
        "ProjectCraft projects (*.projectcraft), and Microsoft Project XML (*.xml) and CSV (*.csv), imported as a new project" => {
            "ProjectCraft projekti (*.projectcraft), Microsoft Project XML (*.xml) un CSV (*.csv), importēti kā jauns projekts"
        }
        "ProjectCraft projects (*.projectcraft)" => "ProjectCraft projekti (*.projectcraft)",
        "Microsoft Project XML (*.xml): a copy; the project stays as it is" => "Microsoft Project XML (*.xml): kopija; projekts paliek nemainīts",
        "CSV (*.csv): a copy; the project stays as it is" => "CSV (*.csv): kopija; projekts paliek nemainīts",
        "LV" | "EN" | "RU" => s,
        _ => s,
    }
}

/// The desktop shell selects Russian. English keys remain the stable labels used by tests and
/// by the command-facing UI; the catalog is deliberately kept here rather than in widgets.
fn russian(s: &str) -> &str {
    match s {
        "Duration" => "Длительность",
        "Predecessors" => "Предшественники",
        "Cost" => "Стоимость",
        "Deadline" => "Крайний срок",
        "Type" => "Тип",
        "Effort Driven" => "Зависит от трудозатрат",
        "Priority" => "Приоритет",
        "Leveling Delay" => "Задержка выравнивания",
        "File" => "Файл",
        "Language" => "Язык",
        "+ Column" => "+ Колонка",
        "Planned finish" => "Плановое окончание",
        "Late, days" => "Просрочка, дней",
        "Collapse all" => "Свернуть всё",
        "Expand all" => "Развернуть всё",
        "Hide every stage's tasks" => "Скрыть работы всех этапов",
        "Show every task" => "Показать все работы",
        "Remember the plan" => "Запомнить план",
        "Forget" => "Забыть",
        "Replace the saved original plan?" => "Заменить сохранённый исходный план?",
        "Replace" => "Заменить",
        "Click the header to rename or delete this column" => "Нажмите заголовок, чтобы переименовать или удалить колонку",
        "Save the current dates and costs as the original plan" => "Сохранить текущие даты и стоимость как исходный план",
        "Remove the original plan" => "Удалить исходный план",
        "Total estimate: {estimate} · Accounting: {accounting} · Total with people: {total}{difference}" => {
            "Всего по смете: {estimate} · Учёт: {accounting} · Всего с людьми: {total}{difference}"
        }
        "Total estimate: {estimate}" => "Всего по смете: {estimate}",
        "Accounting: {accounting}" => "Учёт: {accounting}",
        "Total with people: {total}" => "Всего с людьми: {total}",
        "Cost vs plan: {difference}" => "Разница затрат с планом: {difference}",
        "% Complete" => "% готово",
        "Currency" => "Валюта",
        "Add Column" => "Добавить колонку",
        "Custom Column" => "Своя колонка",
        "Column name" => "Название колонки",
        "Rename or delete this column" => "Переименовать или удалить эту колонку",
        "Add a text column to the Plan" => "Добавить текстовую колонку в план",
        "Delete this column and all its task values?" => "Удалить эту колонку и все её значения?",
        "Type a whole percent from 0 to 100." => "Введите целое число от 0 до 100.",
        ". Some custom columns were not written: all Text1–Text30 fields are already in use" => {
            ". Некоторые свои колонки не записаны: все поля Text1–Text30 уже используются"
        }
        ". Some edited custom values could not be converted; their original MSPDI values were kept" => {
            ". Некоторые изменённые значения своих полей не удалось преобразовать; сохранены исходные значения MSPDI"
        }
        ". Percent complete is not in the CSV copy" => ". Процент готовности не вошёл в копию CSV",
        ". Accounting is not in the copy: only a ProjectCraft project keeps it" => {
            ". Бухгалтерия не вошла в копию: она хранится только в проекте ProjectCraft"
        }
        "/hr" => "/ч",
        "A summary task is scheduled as Fixed Duration and is never effort-driven" => {
            "Сводная работа планируется с фиксированной длительностью и не зависит от ресурсов"
        }
        "A summary task's duration is rolled up from its subtasks" => "Длительность сводной работы складывается из подзадач",
        "Add Exception" => "Добавить исключение",
        "Add Times" => "Добавить интервалы",
        "Always shown" => "Всегда показывается",
        "Choose…" => "Выбрать…",
        "Columns" => "Колонки",
        "Plan columns" => "Колонки плана",
        "Default task type" => "Тип новых работ",
        "Exception hours" => "Часы исключения",
        "Exceptions" => "Исключения",
        "File name:" => "Имя файла:",
        "Fixed Work tasks are always effort driven" => "Работы с фиксированным объёмом всегда зависят от ресурсов",
        "Fixed cost" => "Фиксированная стоимость",
        "For calendar" => "Календарь",
        "From" => "С",
        "Home" => "Домой",
        "Home folder" => "Домашняя папка",
        "Import Report" => "Отчёт об импорте",
        "Reading the file…" => "Чтение файла…",
        "Please wait" => "Пожалуйста, подождите",
        "New tasks" => "Новые работы",
        "New tasks are effort driven" => "Новые работы зависят от ресурсов",
        "Non-working" => "Нерабочий",
        "Overallocated: a resource on this task has more work than its Max Units allow on a day it works on it." => {
            "Перегрузка: в этот рабочий день у ресурса больше работы, чем разрешают его максимальные единицы."
        }
        "Project start" => "Начало проекта",
        "Recover unsaved changes?" => "Восстановить несохранённые изменения?",
        "Remove" => "Убрать",
        "Resize task sheet" => "Изменить ширину листа работ",
        "Resource Name" => "Название ресурса",
        "Restore" => "Восстановить",
        "Restored unsaved changes" => "Несохранённые изменения восстановлены",
        "Result" => "Результат",
        "Converted" => "Преобразовано",
        "Dropped" => "Пропущено",
        "Kept for export" => "Сохранено для экспорта",
        "Not yet imported" => "Пока не импортировано",
        "Dates differ" => "Даты отличаются",
        "Save As" => "Сохранить как",
        "Save changes?" => "Сохранить изменения?",
        "Show All" => "Показать всё",
        "Show assignment units as a" => "Показывать единицы назначения как",
        "Subtasks" => "Подзадачи",
        "Take away every levelling delay" => "Убрать все задержки выравнивания",
        "Task: {name}" => "Работа: {name}",
        "To" => "По",
        "Total" => "Итого",
        "Today" => "Сегодня",
        "Untitled" => "Без названия",
        "Up" => "Вверх",
        "Up one level" => "На уровень выше",
        "Use Project Times" => "Использовать время проекта",
        "Where" => "Где",
        "Why" => "Почему",
        "Work" => "Трудозатраты",
        "Working" => "Рабочий",
        "Working times for" => "Рабочее время для",
        "YYYY-MM-DD" => "ГГГГ-ММ-ДД",
        "You can undo this." => "Это можно отменить.",
        "Zoom" => "Масштаб",
        "as the project calendar" => "как календарь проекта",
        "its own" => "собственный",
        "{count} tasks selected: Assign and Remove act on all of them." => "Выбрано работ: {count}; Назначить и Убрать действуют на все.",
        "{names}: no working weekday on their own calendar, so scheduled on the project calendar" => {
            "{names}: в собственном календаре нет рабочих дней, поэтому работа идёт по календарю проекта"
        }
        "Project" => "Проект",
        "View" => "Вид",
        "Resource" => "Ресурсы",
        "Open" => "Открыть",
        "Open…" => "Открыть…",
        "Open Recent" => "Недавние файлы",
        "Save" => "Сохранить",
        "Save As…" => "Сохранить как…",
        "Export" => "Экспорт",
        "Cancel" => "Отмена",
        "Close" => "Закрыть",
        ". Done marks and Accounting are not in the copy: only a ProjectCraft project keeps them" => {
            ". Галочки «Готово» и «Бухгалтерия» в копию не вошли: они хранятся только в проекте ProjectCraft"
        }
        "All columns" => "Все колонки",
        "Scale" => "Масштаб",
        "Type the date as DD.MM.YYYY" => "Введите дату в формате ДД.ММ.ГГГГ",
        "The finish can't be before the start" => "Конец не может быть раньше начала",
        "That is not a working day: the task ends on the working day before" => "Это нерабочий день: работа заканчивается в рабочий день перед ним",
        "Type an amount in the project's currency" => "Введите сумму в валюте проекта",
        "New task" => "Новая работа",
        "Jan" => "Янв",
        "Feb" => "Фев",
        "Mar" => "Мар",
        "Apr" => "Апр",
        "May" => "Май",
        "Jun" => "Июн",
        "Jul" => "Июл",
        "Aug" => "Авг",
        "Sep" => "Сен",
        "Oct" => "Окт",
        "Nov" => "Ноя",
        "Dec" => "Дек",
        "Starts {start}: a link or a non-working day puts it there." => {
            "Начало {start}: так получается из-за связи с другой работой или выходного дня."
        }
        "Starts {start}: the project starts {project}. Change that in Project › Options." => {
            "Начало {start}: проект начинается {project}. Изменить: Проект › Настройки."
        }
        "Saved {path}" => "Сохранено: {path}",
        "Opened {path}" => "Открыт {path}",
        "Imported {path} as a new project; Save keeps it as a ProjectCraft project" => {
            "Файл открыт: {path}. «Сохранить» запишет его как проект ProjectCraft"
        }
        "Apply" => "Применить",
        "Don't Save" => "Не сохранять",
        "Undo" => "Отменить",
        "Redo" => "Повторить",
        "New Task" => "Новая работа",
        "New Resource" => "Новый человек",
        "Assign Resources…" => "Назначить людей…",
        "Assign Resources" => "Назначить людей",
        "Assign" => "Назначить",
        "Gantt Chart" => "Диаграмма Ганта",
        "Resource Sheet" => "Люди",
        "Resource Usage" => "Загрузка",
        "Change Working Time…" => "Рабочее время…",
        "Options…" => "Параметры…",
        "Columns…" => "Колонки…",
        "Level All" => "Выровнять всё",
        "Clear Leveling" => "Убрать выравнивание",
        "Zoom In" => "Увеличить масштаб",
        "Zoom Out" => "Уменьшить масштаб",
        "Timescale" => "Масштаб времени",
        "Days" => "Дни",
        "Weeks" => "Недели",
        "Months" => "Месяцы",
        "Plan" => "План",
        "More" => "Ещё",
        "Task Name" => "Работа",
        "Resource Names" => "Кто",
        "Start" => "Начало",
        "Finish" => "Конец",
        "Fixed Cost" => "Смета",
        "Accounting" => "Бухгалтерия",
        "ID" => "№",
        "Done" => "Готово",
        "Add new task" => "+ Добавить работу",
        "Subtask" => "Подзадача",
        "Outdent" => "Уровень выше",
        "Link" => "Связать",
        "Unlink" => "Убрать связь",
        "Delete" => "Удалить",
        "Start date" => "Дата начала",
        "Finish date" => "Дата окончания",
        "Date" => "Дата",
        "Project calendar" => "Календарь проекта",
        "Working days" => "Рабочие дни",
        "Project Options" => "Параметры проекта",
        "Change Working Time" => "Изменить рабочее время",
        "Total estimate: {estimate} · Accounting: {accounting} · Total with people: {total}" => {
            "Итого смета: {estimate} · Бухгалтерия: {accounting} · Всего с работой людей: {total}"
        }
        "A summary task is rolled up from its subtasks and cannot be edited" => "Сводная работа рассчитывается по подзадачам и не редактируется",
        "The date is not a working day; the calendar will schedule it on a working day" => {
            "Эта дата нерабочая; календарь назначит работу на рабочий день"
        }
        "Start {start} · Finish {finish} · Cost {cost}" => "Начало {start} · Конец {finish} · Стоимость {cost}",
        "Can't schedule: {error}" => "Не удалось составить план: {error}",
        "{name} is assigned to {count} task(s). Deleting it removes those assignments." => {
            "{name} назначен на работ: {count}. Удаление уберёт эти назначения."
        }
        "The {n} resources selected are assigned to {count} task(s). Deleting them removes those assignments." => {
            "Выбранные ресурсы ({n}) назначены на работ: {count}. Удаление уберёт эти назначения."
        }
        "Delete Resource" => "Удалить ресурс",
        "Change Resource Type" => "Изменить тип ресурса",
        "{name} is assigned to {count} task(s). Making it a {type} resource removes those assignments." => {
            "{name} назначен на работ: {count}. Изменение типа на «{type}» уберёт эти назначения."
        }
        "Change Type" => "Изменить тип",
        "No resources yet. Press Insert or New Resource to add one." => {
            "Ресурсов пока нет. Нажмите Insert или «Новый ресурс», чтобы добавить ресурс."
        }
        "Doesn't apply to a {type} resource" => "Не применяется к ресурсу типа «{type}»",
        "Overallocated: more work on some days than Max Units allow on this resource's calendar (see Resource Usage)" => {
            "Перегрузка: в некоторые дни работы больше, чем допускают максимальные единицы в календаре ресурса (см. Загрузка)"
        }
        "Autosaved {path}" => "Автоматически сохранено: {path}",
        "Couldn't autosave: {error}" => "Не удалось сохранить автоматически: {error}",
        "Couldn't write the recovery copy: {error}" => "Не удалось записать копию восстановления: {error}",
        "Couldn't restore: {error}" => "Не удалось восстановить: {error}",
        "Couldn't delete the recovery copy: {error}" => "Не удалось удалить копию восстановления: {error}",
        "ProjectCraft closed before changes to {name} were saved. A recovery copy of them was kept." => {
            "ProjectCraft закрылся до сохранения изменений в {name}. Копия восстановления сохранена."
        }
        "Restore opens them as unsaved changes. Discard deletes the recovery copy." => {
            "Восстановить откроет их как несохранённые изменения. Отбросить удалит копию восстановления."
        }
        "Discard" => "Отбросить",
        "Autosave" => "Автосохранение",
        "Save the file every 2 minutes while it has unsaved changes" => "Сохранять файл каждые 2 минуты, пока есть несохранённые изменения",
        "No resources yet. Add them in the Resource Sheet." => "Ресурсов пока нет. Добавьте их на листе ресурсов.",
        "Overallocated: red days have more work than Max Units allow on this resource's calendar" => {
            "Перегрузка: в красные дни работы больше, чем допускают максимальные единицы в календаре ресурса"
        }
        "Enter times as H:MM, such as 8:00 or 17:30." => "Введите время в формате Ч:ММ, например 8:00 или 17:30.",
        "Each working time must end after it starts." => "Каждый рабочий интервал должен заканчиваться после начала.",
        "Working times must be in order and must not overlap." => "Рабочие интервалы должны идти по порядку и не пересекаться.",
        "Assign resources to the selected tasks (Alt+F10)" => "Назначить ресурсы выбранным работам (Alt+F10)",
        "Type Fixed Units, Fixed Duration or Fixed Work." => {
            "Введите «Фиксированные единицы», «Фиксированная длительность» или «Фиксированный объём»."
        }
        "Type Yes or No." => "Введите «Да» или «Нет».",
        "Type a priority from 0 to 1000." => "Введите приоритет от 0 до 1000.",
        "Delay tasks until no resource is overallocated, day by day" => "Откладывать работы по дням, пока ни один ресурс не перегружен",
        "Show or hide the task sheet's columns" => "Показывать или скрывать колонки листа работ",
        "The task sheet's columns; saved with the project" => "Колонки листа работ; сохраняются вместе с проектом",
        "Based on the project calendar: only what differs is its own." => "По календарю проекта: собственными являются только отличия.",
        "Non-working: add working times to work this day." => "Нерабочий: добавьте рабочие интервалы, чтобы работать в этот день.",
        "Delete these working times" => "Удалить эти рабочие интервалы",
        "This weekday follows the project calendar again" => "Этот день недели снова следует календарю проекта",
        "The project calendar's exceptions apply too, except on a day with one of its own." => {
            "Действуют и исключения календаря проекта, кроме дня с собственным исключением."
        }
        "None: every day follows its weekday." => "Нет: каждый день следует своему дню недели.",
        "Blank: the default hours" => "Пусто: часы по умолчанию",
        "Levelling delays a summary task's subtasks, never the summary" => {
            "Выравнивание задерживает подзадачи сводной работы, но не саму сводную работу"
        }
        "Constraint conflict: a link can't be honoured, so this task keeps its constraint date and has negative slack." => {
            "Конфликт ограничений: связь нельзя выполнить, поэтому работа сохраняет дату ограничения и получает отрицательный резерв."
        }
        "Missed deadline: this task finishes after its deadline, so it has negative slack." => {
            "Срок пропущен: работа заканчивается после срока, поэтому у неё отрицательный резерв."
        }
        "Hours per day must be 1 to 24, in whole minutes (such as 7.5)." => "Часы в день должны быть от 1 до 24, целыми минутами (например, 7,5).",
        "Hours per week must be 1 to 168, in whole minutes (such as 37.5)." => {
            "Часы в неделю должны быть от 1 до 168, целыми минутами (например, 37,5)."
        }
        "Days per month must be a whole number from 1 to 31." => "Дни в месяце должны быть целым числом от 1 до 31.",
        "Currency must be a three-letter ISO code, such as GBP, EUR or USD." => {
            "Валюта должна быть трёхбуквенным кодом ISO, например GBP, EUR или USD."
        }
        "Decimal places must be a whole number from 0 to 4." => "Знаков после запятой должно быть целым числом от 0 до 4.",
        "Converting durations between hours, days, weeks and months; the currency of every amount; how units show" => {
            "Пересчёт длительностей между часами, днями, неделями и месяцами; валюта всех сумм; вид единиц"
        }
        "Assignment units" => "Единицы назначения",
        "Half time shows as 50%, full time as 100%." => "Половина времени показывается как 50%, полное время — как 100%.",
        "Half time shows as 0.5, full time as 1. Typing 50% still works." => {
            "Половина времени показывается как 0,5, полное время — как 1. Ввод 50% тоже работает."
        }
        "Couldn't save: {path} is a Microsoft Project XML or CSV name; ProjectCraft saves .projectcraft files" => {
            "Не удалось сохранить: {path} — имя Microsoft Project XML или CSV; ProjectCraft сохраняет файлы .projectcraft"
        }
        "Couldn't export: {path} is the project's own file" => "Не удалось экспортировать: {path} — это файл самого проекта",
        "Exported a copy as {format}: {path}" => "Копия экспортирована как {format}: {path}",
        "Couldn't export: {error}" => "Не удалось экспортировать: {error}",
        "Couldn't open: {error}" => "Не удалось открыть: {error}",
        "Couldn't import: {error}" => "Не удалось импортировать: {error}",
        "Couldn't remove a temporary file left by an unfinished save" => {
            "Не удалось удалить временный файл, оставшийся после незавершённого сохранения"
        }
        "Couldn't save: {error}" => "Не удалось сохранить: {error}",
        "Do you want to save the changes you made to {name}?" => "Сохранить изменения в {name}?",
        "{name} - ProjectCraft" => "{name} — ProjectCraft",
        "{format}…" => "{format}…",
        "Write a copy for another program; the project stays as it is" => "Записать копию для другой программы; проект останется без изменений",
        "{file}: {tasks} tasks imported as a new, untitled project. ProjectCraft worked out every date; none were taken from the file." => {
            "{file}: импортировано работ: {tasks}, новый проект без названия. ProjectCraft вычислил все даты; ни одна не взята из файла."
        }
        "Everything in the file was imported." => "Весь файл импортирован.",
        "Parts of the file converted, dropped, kept for export or not imported yet, and tasks whose dates differ from the file's:" => {
            "Часть файла преобразована, отброшена, сохранена для экспорта или ещё не импортирована; даты следующих работ отличаются от файла:"
        }
        "Feature" => "Возможность",
        "Copy Report" => "Копировать отчёт",
        "Copy the report as text" => "Копировать отчёт как текст",
        "No resources assigned" => "Ресурсы не назначены",
        "No costs" => "Нет затрат",
        "Added {name} to the Resource Sheet as a work resource (100% Max Units)." => {
            "{name} добавлен на лист ресурсов как рабочий ресурс (максимальные единицы 100%)."
        }
        "Added {names} to the Resource Sheet as work resources (100% Max Units)." => {
            "{names} добавлены на лист ресурсов как рабочие ресурсы (максимальные единицы 100%)."
        }
        "Select a task to assign resources to." => "Выберите работу, чтобы назначить ресурсы.",
        "Units and work shown are for {name}." => "Показаны единицы и трудозатраты для {name}.",
        "No resources yet. Add them in the Resource Sheet, or type a name in the Resource Names column." => {
            "Ресурсов пока нет. Добавьте их на листе ресурсов или введите имя в колонке «Ресурсы»."
        }
        "Assigned to {count} of the {total} selected tasks" => "Назначено работ: {count} из {total} выбранных",
        "Standard rate: {rate}" => "Стандартная ставка: {rate}",
        "Units: a percentage for people and equipment (50%); for materials a quantity (5 tons) or a rate (2 tons/d)." => {
            "Единицы: для людей и оборудования процент (50%); для материалов количество (5 т) или норма (2 т/д)."
        }
        "Units: a decimal for people and equipment (0.5, or 50%); for materials a quantity (5 tons) or a rate (2 tons/d)." => {
            "Единицы: для людей и оборудования десятичное число (0,5 или 50%); для материалов количество (5 т) или норма (2 т/д)."
        }
        "Units: the share of each resource's working time (50% is half its day)." => {
            "Единицы: доля рабочего времени ресурса (50% — половина его дня)."
        }
        "Units: the share of each resource's working time (0.5 is half its day; 50% works too)." => {
            "Единицы: доля рабочего времени ресурса (0,5 — половина дня; можно и 50%)."
        }
        "Export as {format}" => "Экспортировать как {format}",
        "{name} wasn't found." => "{name} не найден.",
        "{name} already exists. Choose Save again to replace it." => "{name} уже существует. Нажмите «Сохранить» ещё раз, чтобы заменить его.",
        "This folder can't be read: {error}" => "Не удалось прочитать папку: {error}",
        "Showing the first {count} items." => "Показаны первые элементы: {count}.",
        "No folders or projects here." => "Здесь нет папок или проектов.",
        "ProjectCraft projects (*.projectcraft), and Microsoft Project XML (*.xml) and CSV (*.csv), imported as a new project" => {
            "Проекты ProjectCraft (*.projectcraft), Microsoft Project XML (*.xml) и CSV (*.csv), импортируются как новый проект"
        }
        "ProjectCraft projects (*.projectcraft)" => "Проекты ProjectCraft (*.projectcraft)",
        "Microsoft Project XML (*.xml): a copy; the project stays as it is" => "Microsoft Project XML (*.xml): копия; проект останется без изменений",
        "CSV (*.csv): a copy; the project stays as it is" => "CSV (*.csv): копия; проект останется без изменений",
        "EUR" | "USD" => s,
        _ => s,
    }
}

/// The pseudo-language form of `s`, interned so it can be handed out as `&'static str`.
fn pseudo(s: &str) -> &'static str {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(done) = cache.get(s) {
        return done;
    }
    // `{placeholders}` stay as they are.
    let mut inside = false;
    let out: String = s
        .chars()
        .map(|c| {
            match c {
                '{' => inside = true,
                '}' => inside = false,
                _ => {}
            }
            if inside {
                return c;
            }
            match c {
                'a' => 'á',
                'e' => 'é',
                'i' => 'í',
                'o' => 'ó',
                'u' => 'ú',
                'A' => 'Á',
                'E' => 'É',
                'O' => 'Ó',
                'U' => 'Ú',
                _ => c,
            }
        })
        .collect();
    // The catalog is small and fixed (interface strings), so leaking each form once is bounded.
    let leaked: &'static str = Box::leak(out.into_boxed_str());
    cache.insert(s.to_string(), leaked);
    leaked
}

/// Fill `{name}` placeholders in a (translated) template.
pub fn fmt(template: &str, args: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (k, v) in args {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use projectcraft_engine::interchange::{Format, import};

    fn assert_no_common_english_words(text: &str) {
        let text = text.replace("ProjectCraft", "").replace("MS Project", "").replace("XML", "").replace("CSV", "");
        let common = [
            "the",
            "and",
            "is",
            "not",
            "task",
            "project",
            "this",
            "one",
            "on",
            "in",
            "of",
            "up",
            "itself",
            "work",
            "date",
            "dates",
            "file",
            "used",
            "more",
            "resource",
            "resources",
            "assignment",
            "assignments",
            "calendar",
            "days",
            "day",
            "to",
            "from",
            "as",
            "read",
            "readable",
            "later",
            "version",
            "couldn",
            "doesn",
            "has",
            "with",
            "for",
            "each",
            "it",
            "their",
            "its",
            "only",
            "first",
            "last",
            "column",
            "columns",
            "row",
            "rows",
            "start",
            "finish",
        ];
        for word in text.split(|c: char| !c.is_ascii_alphabetic()) {
            assert!(!common.contains(&word.to_ascii_lowercase().as_str()), "English word {word:?} in translated reason {text:?}");
        }
    }

    #[test]
    fn formatting_and_pseudo() {
        assert_eq!(fmt("Start {start} · Finish {finish}", &[("start", "Mon"), ("finish", "Fri")]), "Start Mon · Finish Fri");
        assert_eq!(pseudo("Task {name}"), "Tásk {name}");
        assert_eq!(t("Undo"), "Undo");
    }

    #[test]
    fn every_reason_in_import_reports_has_lv_and_ru_text() {
        let mspdi = include_bytes!("../../interchange/tests/fixtures/garden-studio.xml");
        let csv = include_bytes!("../../interchange/tests/fixtures/kitchen-refit.csv");
        let date_errors = r#"<Project><StartDate>2026-03-02T08:00:00</StartDate><Tasks>
            <Task><UID>1</UID><ID>1</ID><Name>Amber marker</Name><OutlineLevel>1</OutlineLevel><Duration>PT4H</Duration><DurationFormat>7</DurationFormat><Manual>1</Manual><Start>2026-03-02T13:00:00</Start><Finish>2026-03-02T17:00:00</Finish></Task>
            <Task><UID>2</UID><ID>2</ID><Name>Blue marker</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H</Duration><DurationFormat>7</DurationFormat><PredecessorLink><PredecessorUID>1</PredecessorUID><Type>1</Type></PredecessorLink></Task>
            <Task><UID>3</UID><ID>3</ID><Name>Later marker</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H</Duration><DurationFormat>7</DurationFormat><Manual>0</Manual><Start>2026-04-24T08:00:00</Start><Finish>2026-04-24T17:00:00</Finish></Task>
            <Task><UID>4</UID><ID>4</ID><Name>Last marker</Name><OutlineLevel>1</OutlineLevel><Duration>PT8H</Duration><DurationFormat>7</DurationFormat><PredecessorLink><PredecessorUID>3</PredecessorUID><Type>1</Type></PredecessorLink></Task>
        </Tasks></Project>"#;
        let reports = [
            import(Format::Mspdi, mspdi).unwrap().report,
            import(Format::Csv, csv).unwrap().report,
            import(Format::Mspdi, date_errors.as_bytes()).unwrap().report,
        ];
        let extra = ReportLine {
            outcome: Outcome::DatesDiffer,
            feature: "Start and finish".into(),
            place: "UID 0, not in the file to ID 2 Rainy day".into(),
            why: "the file has 2026-03-02 to 2026-03-05; the interruption itself is not shown".into(),
        };
        let extra_report = ImportReport { format: Format::Mspdi, tasks: 1, lines: vec![extra] };
        set_current(Lang::Latvian);
        println!("LV garden report:\n{}", import_report_text(&reports[0]));
        println!("LV kitchen report:\n{}", import_report_text(&reports[1]));
        set_current(Lang::Russian);
        println!("RU garden report:\n{}", import_report_text(&reports[0]));
        println!("RU kitchen report:\n{}", import_report_text(&reports[1]));
        for report in reports.iter().chain(std::iter::once(&extra_report)) {
            for line in &report.lines {
                set_current(Lang::Latvian);
                let (_, feature, place, why) = import_report_line(line);
                assert!(!feature.is_empty() && !place.is_empty() && !why.is_empty());
                assert_no_common_english_words(&why);
                assert!(!place.contains("UID"));
                assert!(!why.contains("2026-03-02"));
                if line.why.contains("2026-03-02") {
                    assert!(why.contains("02.03.2026"));
                }
                set_current(Lang::Russian);
                let (_, feature, place, why) = import_report_line(line);
                assert!(!feature.is_empty() && !place.is_empty() && !why.is_empty());
                assert_no_common_english_words(&why);
                assert!(!place.contains("UID"));
                assert!(!why.contains("2026-03-02"));
                if line.why.contains("2026-03-02") {
                    assert!(why.contains("02.03.2026"));
                }
            }
        }
        set_current(Lang::English);
    }

    #[test]
    fn report_places_translate_structural_words_and_plural_forms() {
        let line = |place: &str| ReportLine {
            outcome: Outcome::Dropped,
            feature: "Duration".into(),
            place: place.into(),
            why: "the file gives none; 1 day used".into(),
        };
        set_current(Lang::Latvian);
        assert_eq!(import_report_line(&line("ID 1 Keep and 8 more tasks")).2, "Ieraksts 1 Keep un vēl 8 uzdevumi");
        assert_eq!(import_report_line(&line("7 fields")).2, "7 lauki");
        assert_eq!(import_report_line(&line("1 work week")).2, "1 darba nedēļa");
        set_current(Lang::Russian);
        assert_eq!(import_report_line(&line("ID 1 Keep and 8 more tasks")).2, "Запись 1 Keep и ещё 8 задач");
        assert_eq!(import_report_line(&line("7 fields")).2, "7 полей");
        assert_eq!(import_report_line(&line("21 tasks")).2, "21 задача");
        set_current(Lang::English);
    }
}
