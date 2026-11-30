//! Every unauthorized change must fail, and the unmodified controls must pass.
use super::{
    edit::Package,
    export, fixture,
    fixture::{find_row, FIRST, SECOND},
    model::Measure,
    package::Book,
    reference,
    spec::Spec,
};
use anyhow::Result;

type Change = Box<dyn Fn(&mut Package)>;

// Worksheets of the generated workbook: the workers are ordered by name.
const README: usize = 0;
const RULES: usize = 1;
const DOIS: usize = 2;
const UM: usize = 3;
const TOTALS: usize = 5;
const BY_RUBRIC: usize = 6;
const PERCENTAGE: usize = 7;

// Worksheets of the reference workbook.
const REF_UM: usize = 2;
const REF_TOTALS: usize = 5;
const REF_BY_RUBRIC: usize = 6;
const REF_PERCENTAGE: usize = 7;

pub(super) struct Mutation {
    pub name: &'static str,
    /// Part of the reason, for changes that could fail for an unrelated one.
    pub because: &'static str,
    pub change: Change,
}

fn mutation(name: &'static str, change: impl Fn(&mut Package) + 'static) -> Mutation {
    because(name, "", change)
}

fn because(
    name: &'static str,
    because: &'static str,
    change: impl Fn(&mut Package) + 'static,
) -> Mutation {
    Mutation {
        name,
        because,
        change: Box::new(change),
    }
}

fn spec() -> Spec {
    fixture::specs().remove("inclusive").unwrap()
}

pub(super) fn control(spec: &Spec) -> Vec<u8> {
    fixture::export(spec, &spec.query().unwrap()).unwrap()
}

fn embedded(from: &'static str, to: &'static str) -> impl Fn(&mut Package) {
    move |package| {
        package.part("xl/sharedStrings.xml", |xml| {
            let quoted = |text: &str| {
                if xml.contains("&quot;company_id&quot;") {
                    text.replace('"', "&quot;")
                } else {
                    text.to_owned()
                }
            };
            assert_eq!(xml.matches(&quoted(from)).count(), 1, "{from}");
            xml.replace(&quoted(from), &quoted(to))
        });
    }
}

fn readme(label: &'static str, value: &'static str) -> impl Fn(&mut Package) {
    move |package| {
        let bytes = package.write().unwrap();
        let book = Book::read(&bytes).unwrap();
        let row = find_row(&book, README, &[(0, label)]);
        package.text(README, row, 1, value);
    }
}

/// Append directly below the last row, so only the new content can be wrong.
fn below(sheet: usize, cells: &'static [(u32, &'static str)]) -> impl Fn(&mut Package) {
    move |package| {
        let book = Book::read(&package.write().unwrap()).unwrap();
        let next = book.sheets[sheet].cells.keys().map(|at| at.0 + 1).max();
        package.append(sheet, next.unwrap(), cells);
    }
}

fn readme_number(label: &'static str, value: &'static str) -> impl Fn(&mut Package) {
    move |package| {
        let bytes = package.write().unwrap();
        let book = Book::read(&bytes).unwrap();
        let row = find_row(&book, README, &[(0, label)]);
        package.stored(README, row, 1, value);
    }
}

pub(super) fn export_mutations() -> Vec<Mutation> {
    let spec = spec();
    let book = Book::read(&control(&spec)).unwrap();
    // Row of rubric 42 / A in January, which has 2 hours and R$ 20.10.
    let row = find_row(&book, UM, &[(0, "2026-01"), (1, "42"), (9, "A")]);
    let absent = find_row(&book, UM, &[(0, "2026-02"), (1, "94")]);
    let unknown = find_row(&book, UM, &[(0, "2026-01"), (1, "94")]);
    let zero = find_row(&book, DOIS, &[(0, "2026-01"), (1, "45")]);
    let subtotal = find_row(&book, UM, &[(0, "2026-01"), (2, "Subtotal")]);
    let total = find_row(&book, UM, &[(2, "Total do período")]);
    let rule = find_row(&book, RULES, &[(0, "42"), (1, "A")]);
    let um = find_row(&book, TOTALS, &[(1, FIRST)]);
    let dois = find_row(&book, TOTALS, &[(1, SECOND)]);
    let company = find_row(&book, TOTALS, &[(0, "Total da empresa")]);
    let by_rubric = find_row(&book, BY_RUBRIC, &[(1, FIRST), (3, "42"), (4, "A")]);
    let n = row + 1;
    vec![
        // Typed figures.
        mutation("original value + 0.01", move |p| {
            p.stored(UM, row, 4, "20.11")
        }),
        mutation("original value - 0.01", move |p| {
            p.stored(UM, row, 4, "20.09")
        }),
        mutation("original hours + 0.01", move |p| {
            p.stored(UM, row, 3, "2.01")
        }),
        mutation("value beyond the documented residue", move |p| {
            p.stored(UM, row, 4, "20.10000001")
        }),
        mutation("hours blanked", move |p| p.remove(UM, row, 3)),
        mutation("confirmed zero blanked", move |p| p.remove(DOIS, zero, 3)),
        mutation("absent rubric blanked", move |p| p.remove(UM, absent, 3)),
        mutation("missing quantity filled with zero", move |p| {
            p.part("xl/worksheets/sheet4.xml", |xml| {
                let cell = format!("<c r=\"E{}\"", unknown + 1);
                xml.replacen(
                    &cell,
                    &format!("<c r=\"D{}\"><v>0</v></c>{cell}", unknown + 1),
                    1,
                )
            });
        }),
        // Formulas whose stored result stays correct.
        mutation("considered value multiplied by zero", move |p| {
            p.formula(UM, row, 7, &format!("E{n}*F{n}*0"))
        }),
        mutation("considered value ignores its switch", move |p| {
            p.formula(UM, row, 7, &format!("E{n}"))
        }),
        mutation("considered hours use the value switch", move |p| {
            p.formula(UM, unknown, 8, &format!("D{0}*F{0}", unknown + 1))
        }),
        mutation("considered value is a constant", move |p| {
            p.constant(UM, row, 7)
        }),
        mutation("considered value formula is a constant", move |p| {
            p.formula(UM, row, 7, "20.1")
        }),
        mutation("switch formula points at another rubric", move |p| {
            p.formula(UM, row, 5, "'Rubricas'!D6")
        }),
        mutation("switch formula points at the other decision", move |p| {
            p.formula(UM, row, 5, &format!("'Rubricas'!E{}", rule + 1))
        }),
        mutation("subtotal range truncated", move |p| {
            p.formula(UM, subtotal, 7, &format!("SUM(H6:H{})", subtotal - 1))
        }),
        mutation("subtotal range truncated over a zero row", move |p| {
            p.formula(UM, subtotal, 8, &format!("SUM(I7:I{})", subtotal))
        }),
        mutation("worker total omits a competence", move |p| {
            p.formula(UM, total, 7, &format!("H{}", subtotal + 1))
        }),
        mutation("cross-worker total reference", move |p| {
            p.formula(TOTALS, um, 6, &format!("'Pessoa Dois'!H{}", total + 1))
        }),
        mutation("cross-worker month reference", move |p| {
            p.formula(TOTALS, um, 3, &format!("'Pessoa Dois'!H{}", subtotal + 1))
        }),
        mutation("totals point at another row", move |p| {
            p.formula(TOTALS, um, 6, &format!("G{}", dois + 1))
        }),
        mutation("company total range truncated", move |p| {
            p.formula(TOTALS, company, 6, "SUM(G2:G3)")
        }),
        mutation("rubric total omits a competence", move |p| {
            p.formula(BY_RUBRIC, by_rubric, 5, &format!("SUM('Pessoa Um'!H{n})"))
        }),
        mutation("average ignores the divisor cell", move |p| {
            p.formula(TOTALS, um, 9, &format!("G{}/3", um + 1))
        }),
        mutation("percentage ignores the rate cell", move |p| {
            p.formula(PERCENTAGE, um, 5, &format!("D{}*0.045", um + 1))
        }),
        mutation("unsupported formula", move |p| {
            p.formula(UM, row, 7, &format!("OFFSET(E{n},0,0)*F{n}"))
        }),
        mutation("circular formula", move |p| {
            p.formula(UM, row, 7, &format!("H{n}"))
        }),
        // Stored results and consolidated figures.
        mutation("stored considered value + 0.01", move |p| {
            p.stored(UM, row, 7, "20.11")
        }),
        mutation("stored considered hours + 0.01", move |p| {
            p.stored(UM, row, 8, "2.01")
        }),
        mutation("stored average doubled", move |p| {
            p.stored(TOTALS, um, 9, "95.19")
        }),
        mutation("stored hours average changed", move |p| {
            p.stored(TOTALS, um, 10, "3.59")
        }),
        mutation("divisor of one row changed", move |p| {
            p.stored(TOTALS, um, 8, "2")
        }),
        mutation(
            "divisor metadata changed",
            readme_number("Divisor mensal", "2"),
        ),
        mutation("stored company value changed", move |p| {
            p.stored(TOTALS, company, 6, "191.50")
        }),
        mutation(
            "rate changed",
            readme_number("Percentual adicional", "0.05"),
        ),
        mutation("additional amount changed", move |p| {
            p.stored(PERCENTAGE, um, 5, "6.43")
        }),
        mutation("zero written into a month without an event", move |p| {
            p.part("xl/worksheets/sheet6.xml", |xml| {
                let cell = format!("<c r=\"F{}\"", dois + 1);
                assert!(xml.contains(&cell));
                xml.replacen(
                    &cell,
                    &format!("<c r=\"E{}\"><v>0</v></c>{cell}", dois + 1),
                    1,
                )
            })
        }),
        mutation("month with an event blanked", move |p| {
            p.remove(TOTALS, um, 4)
        }),
        // Rubric decisions and identities.
        mutation("value switch 1 to 0", move |p| {
            p.stored(RULES, rule, 3, "0")
        }),
        mutation("hours switch 1 to 0", move |p| {
            p.stored(RULES, rule, 4, "0")
        }),
        mutation("rubric table in the catalog", move |p| {
            p.text(RULES, rule, 1, "9999")
        }),
        mutation("rubric table in a row", move |p| p.text(UM, row, 9, "9999")),
        mutation("rubric table swapped for a known one", move |p| {
            p.text(UM, row, 9, "B")
        }),
        mutation("rubric table in the rubric totals", move |p| {
            p.text(BY_RUBRIC, by_rubric, 4, "9999")
        }),
        mutation("rubric code in a row", move |p| p.text(UM, row, 1, "43")),
        mutation("rubric description", move |p| p.text(UM, row, 2, "Salário")),
        mutation("rule competences", move |p| {
            p.text(RULES, rule, 5, "2026-01")
        }),
        // Worker identities.
        mutation("worker CPF", |p| p.text(UM, 1, 1, "52998224725")),
        mutation("worker CPF duplicated", |p| p.text(UM, 1, 1, SECOND)),
        mutation("worker matrícula", |p| p.text(UM, 2, 1, "999")),
        mutation("additional worker matrícula", |p| {
            p.text(UM, 2, 1, "0001, 999")
        }),
        mutation("matrícula in the totals", move |p| {
            p.text(TOTALS, um, 2, "999")
        }),
        mutation("name in the totals", move |p| {
            p.text(TOTALS, um, 0, "Outra pessoa")
        }),
        mutation("CPF in the percentage sheet", move |p| {
            p.text(PERCENTAGE, um, 1, SECOND)
        }),
        // Structure.
        because(
            "phantom totals row",
            "identity differs",
            below(TOTALS, &[(0, "Fantasma"), (1, "52998224725"), (6, "5000")]),
        ),
        because(
            "phantom number beside the totals",
            "unidentified row",
            below(TOTALS, &[(20, "5000")]),
        ),
        because(
            "phantom worker row",
            "unrecognized row",
            below(UM, &[(0, "2026-04"), (1, "42"), (2, "HE 50%"), (4, "1")]),
        ),
        mutation("missing detail competence label", move |p| {
            p.text(UM, row, 0, "2026-04")
        }),
        mutation("totals header changed", |p| p.text(TOTALS, 0, 3, "2026-04")),
        mutation("totals unreadable", |p| p.text(TOTALS, 0, 0, "Pessoa")),
        mutation("rubric totals unreadable", |p| {
            p.text(BY_RUBRIC, 0, 3, "Outro")
        }),
        mutation("percentage unreadable", |p| {
            p.text(PERCENTAGE, 0, 3, "Outro")
        }),
        mutation("worker header unreadable", |p| p.text(UM, 4, 4, "Outro")),
        mutation("required worksheet renamed", |p| {
            p.part("xl/workbook.xml", |xml| {
                xml.replace("name=\"Totais\"", "name=\"Outros\"")
            })
        }),
        mutation("worksheet hidden", |p| {
            p.part("xl/workbook.xml", |xml| {
                xml.replacen(
                    "name=\"Pessoa Um\"",
                    "name=\"Pessoa Um\" state=\"hidden\"",
                    1,
                )
            })
        }),
        mutation("row coverage", move |p| {
            p.text(UM, absent, 10, "Consta no evento")
        }),
        mutation("competence coverage", move |p| {
            p.text(UM, subtotal, 10, "Antes da admissão")
        }),
        mutation(
            "unavailable competence presented as before admission",
            move |p| {
                let bytes = p.write().unwrap();
                let book = Book::read(&bytes).unwrap();
                let row = find_row(&book, DOIS, &[(0, "2026-02"), (2, "Subtotal")]);
                p.text(DOIS, row, 10, "Antes da admissão");
            },
        ),
        mutation("worker average label", move |p| {
            p.text(TOTALS, um, 11, "Com remuneração efetiva")
        }),
        // Embedded query.
        mutation(
            "query company",
            embedded(r#""company_id":1,"#, r#""company_id":99,"#),
        ),
        mutation(
            "query first",
            embedded(r#""first":"2026-01""#, r#""first":"2025-12""#),
        ),
        mutation(
            "query last",
            embedded(r#""last":"2026-03""#, r#""last":"2026-02""#),
        ),
        mutation("query name", embedded(r#""name":"""#, r#""name":"pessoa""#)),
        mutation("query cpf", embedded(r#""cpf":"""#, r#""cpf":"012""#)),
        mutation(
            "query matrícula",
            embedded(r#""matricula":"""#, r#""matricula":"15""#),
        ),
        mutation(
            "query status",
            embedded(r#""status":null"#, r#""status":"active""#),
        ),
        mutation(
            "query group",
            embedded(r#""group":"person""#, r#""group":"relationship""#),
        ),
        mutation(
            "query coverage",
            embedded(r#""coverage":"with_remuneration""#, r#""coverage":"all""#),
        ),
        mutation(
            "query overtime",
            embedded(r#""overtime":"all""#, r#""overtime":"with_overtime""#),
        ),
        mutation(
            "query sort",
            embedded(r#""sort":"name""#, r#""sort":"value""#),
        ),
        mutation(
            "query reference profile",
            embedded(
                r#""reference_profile":false"#,
                r#""reference_profile":true"#,
            ),
        ),
        mutation(
            "query catalog",
            embedded(r#""catalog_id":null"#, r#""catalog_id":2"#),
        ),
        mutation(
            "query profile",
            embedded(r#""profile_id":null"#, r#""profile_id":2"#),
        ),
        mutation(
            "query average method",
            embedded(
                r#""average_method":"inclusive""#,
                r#""average_method":"elapsed""#,
            ),
        ),
        mutation(
            "query rate",
            embedded(r#""rate":"0.045""#, r#""rate":"0.05""#),
        ),
        mutation(
            "query rate removed",
            embedded(r#""rate":"0.045""#, r#""rate":null"#),
        ),
        mutation(
            "query overrides",
            embedded(
                r#""overrides":[]"#,
                r#""overrides":[{"rubric":{"code":"42","table":"A"},"include_value":false,"count_hours":null}]"#,
            ),
        ),
        mutation("query page", embedded(r#""page":1"#, r#""page":2"#)),
        mutation(
            "query worker",
            embedded(
                r#""worker":null"#,
                r#""worker":{"cpf":"01234567890","contract":null}"#,
            ),
        ),
        mutation("query field removed", embedded(r#""sort":"name","#, "")),
        mutation(
            "query field added",
            embedded(r#""page":1"#, r#""page":1,"extra":1"#),
        ),
        // Leia-me metadata.
        mutation("metadata company", readme("Identificador da empresa", "2")),
        mutation("metadata company name", readme("Empresa", "Outra")),
        mutation(
            "metadata employer",
            readme("Inscrição do empregador", "00000000"),
        ),
        mutation("metadata first", readme("Competência inicial", "2020-01")),
        mutation("metadata last", readme("Competência final", "2026-02")),
        mutation(
            "metadata competences",
            readme("Competências selecionadas", "2026-01, 2026-03"),
        ),
        mutation(
            "metadata effective competences",
            readme("Competências com remuneração efetiva", "2026-01, 2026-03"),
        ),
        mutation(
            "metadata divisor method",
            readme("Método do divisor", "Meses decorridos"),
        ),
        mutation(
            "metadata status",
            readme("Situação atual do vínculo", "Ativo"),
        ),
        mutation("metadata group", readme("Agrupamento", "Por vínculo")),
        mutation(
            "metadata coverage",
            readme("Cobertura", "Somente sem remuneração efetiva"),
        ),
        mutation("metadata catalog", readme("Catálogo selecionado", "2")),
        mutation("metadata profile", readme("Perfil selecionado", "2")),
        mutation(
            "metadata applied catalog",
            readme(
                "Catálogo e perfil vigentes",
                "Outro · Fonte · Perfil · 2026-01 a 2026-03",
            ),
        ),
        mutation(
            "metadata averages",
            readme("Médias", "Sem ressalva de cobertura"),
        ),
        mutation(
            "metadata unknown coverage",
            readme("Cobertura desconhecida", "0"),
        ),
        mutation(
            "metadata missing quantities",
            readme("Quantidades incompletas", "Não"),
        ),
        mutation(
            "metadata workers",
            readme_number("Trabalhadores com remuneração", "4"),
        ),
        mutation(
            "metadata workers with value",
            readme_number("Trabalhadores com valor considerado", "3"),
        ),
        because(
            "metadata added",
            "unexpected metadata",
            below(README, &[(0, "Novo"), (1, "x")]),
        ),
        because(
            "metadata repeated",
            "repeated metadata",
            below(README, &[(0, "Competência inicial"), (1, "2026-01")]),
        ),
        because(
            "metadata review line",
            "unexpected metadata",
            below(README, &[(0, "Rubrica a revisar"), (1, "42")]),
        ),
    ]
}

pub(super) fn reference_mutations() -> Vec<Mutation> {
    // Sheet PESSOA UM, January, rubric 42: 3.5 hours and R$ 35.15 in row 7.
    vec![
        mutation("original value + 0.01", |p| p.stored(REF_UM, 6, 4, "35.16")),
        mutation("original hours + 0.01", |p| p.stored(REF_UM, 6, 3, "3.51")),
        mutation("original value blanked", |p| p.remove(REF_UM, 8, 4)),
        mutation("original quantity blanked", |p| p.remove(REF_UM, 8, 3)),
        mutation("undeclared binary residue", |p| {
            p.stored(REF_UM, 6, 4, "35.150000000000006")
        }),
        mutation("declared residue gone", |p| p.stored(3, 16, 4, "8.36")),
        mutation("considered value doubled", |p| {
            p.formula(REF_UM, 6, 7, "E7*2")
        }),
        mutation("considered value reordered", |p| {
            p.formula(REF_UM, 6, 7, "F7*E7")
        }),
        mutation("lookup range truncated", |p| {
            p.formula(
                REF_UM,
                6,
                5,
                "INDEX(Rubricas!$C$5:$C$7,MATCH(B7,Rubricas!$A$5:$A$7,0))",
            )
        }),
        mutation("value switch 1 to 0", |p| p.stored(1, 4, 2, "0")),
        mutation("hours switch 1 to 0", |p| p.stored(1, 4, 3, "0")),
        mutation("rubric catalog header", |p| p.text(1, 3, 5, "Soma")),
        mutation("rubric catalog total", |p| p.stored(1, 4, 5, "1")),
        mutation("rubric catalog header and total", |p| {
            p.text(1, 3, 5, "Soma");
            p.stored(1, 4, 5, "1");
        }),
        mutation("rubric catalog range truncated", |p| {
            p.part("xl/worksheets/sheet2.xml", |xml| {
                xml.replacen("$E$18", "$E$17", 1)
            })
        }),
        mutation("rubric code", |p| p.stored(1, 4, 0, "43")),
        mutation("rubric description", |p| p.text(1, 4, 1, "Outra")),
        mutation("original hours total", |p| p.stored(REF_UM, 18, 3, "1")),
        mutation("original value total", |p| p.stored(REF_UM, 18, 4, "1")),
        mutation("considered value total", |p| p.stored(REF_UM, 18, 7, "1")),
        mutation("considered hours total", |p| p.stored(REF_UM, 18, 8, "1")),
        mutation("total range truncated", |p| {
            p.formula(REF_UM, 18, 7, "SUM(H7:H17)")
        }),
        mutation("total label", |p| p.text(REF_UM, 18, 0, "Soma")),
        mutation("competence is text", |p| p.text(REF_UM, 6, 0, "jan")),
        mutation("competence of another month", |p| {
            p.stored(REF_UM, 6, 0, "46054")
        }),
        mutation("row rubric", |p| p.stored(REF_UM, 6, 1, "45")),
        mutation("worker header", |p| p.text(REF_UM, 5, 4, "Outro")),
        mutation("worker CPF", |p| p.text(REF_UM, 2, 1, "529.982.247-25")),
        mutation("worker CPF duplicated", |p| {
            p.text(REF_UM, 2, 1, "000.000.000-02")
        }),
        mutation("worker CPF unreadable", |p| p.text(REF_UM, 2, 1, "?")),
        mutation("worker matrícula", |p| p.text(REF_UM, 3, 1, "999")),
        mutation("reviewed matrícula label changed", |p| {
            p.text(3, 3, 1, "200")
        }),
        mutation("reviewed matrícula label corrected", |p| {
            p.text(3, 3, 1, "200, 201")
        }),
        mutation("worker title period", |p| {
            p.text(REF_UM, 0, 0, "Horas extras e reflexos – 12/2025 a 03/2026")
        }),
        mutation("grand total", |p| p.stored(REF_TOTALS, 7, 6, "999999")),
        mutation("month total", |p| p.stored(REF_TOTALS, 7, 3, "999999")),
        mutation("hours total", |p| p.stored(REF_TOTALS, 7, 7, "1")),
        mutation("totals link to another worker", |p| {
            p.formula(REF_TOTALS, 4, 7, "'PESSOA DOIS'!I19")
        }),
        mutation("totals unreadable", |p| {
            p.text(REF_TOTALS, 3, 0, "Pessoa");
            p.text(REF_TOTALS, 3, 1, "Doc");
        }),
        mutation("totals unreadable and wrong", |p| {
            p.text(REF_TOTALS, 3, 0, "Pessoa");
            p.text(REF_TOTALS, 3, 1, "Doc");
            p.stored(REF_TOTALS, 7, 6, "999999");
        }),
        mutation("totals month header", |p| {
            p.stored(REF_TOTALS, 3, 3, "45992")
        }),
        mutation("totals worker name", |p| p.text(REF_TOTALS, 4, 0, "Outra")),
        because(
            "phantom totals row",
            "unexpected cell",
            below(REF_TOTALS, &[(0, "FANTASMA"), (6, "5000")]),
        ),
        mutation("rubric totals unreadable and wrong", |p| {
            p.text(REF_BY_RUBRIC, 3, 0, "Pessoa");
            p.text(REF_BY_RUBRIC, 3, 1, "Doc");
            p.stored(REF_BY_RUBRIC, 8, 7, "1");
        }),
        mutation("rubric total", |p| p.stored(REF_BY_RUBRIC, 5, 3, "1")),
        mutation("percentage unreadable and wrong", |p| {
            p.text(REF_PERCENTAGE, 4, 0, "Pessoa");
            p.text(REF_PERCENTAGE, 4, 1, "Doc");
            p.stored(REF_PERCENTAGE, 8, 5, "1");
        }),
        mutation("rate", |p| p.stored(REF_PERCENTAGE, 2, 1, "0.05")),
        mutation("additional amount", |p| p.stored(REF_PERCENTAGE, 5, 4, "1")),
        mutation("rate not used", |p| {
            p.formula(REF_PERCENTAGE, 5, 4, "D6*0.045")
        }),
        mutation("Leia-me period", |p| {
            p.text(0, 2, 1, "Competências (perApur) de 12/2025 a 03/2026.")
        }),
        mutation("Leia-me title", |p| {
            p.text(0, 0, 0, "Leia-me 12/2025 a 03/2026")
        }),
        mutation("Leia-me rubrics", |p| {
            p.text(0, 3, 1, "42 (HE 50%), 45 (HE 100%) e 94.")
        }),
        mutation("required worksheet renamed", |p| {
            p.part("xl/workbook.xml", |xml| {
                xml.replace("name=\"Rubricas\"", "name=\"Outros\"")
            })
        }),
        mutation("worksheet hidden", |p| {
            p.part("xl/workbook.xml", |xml| {
                xml.replacen("name=\"Totais\"", "name=\"Totais\" state=\"hidden\"", 1)
            })
        }),
    ]
}

pub(super) fn apply(bytes: &[u8], mutation: &Mutation) -> Result<Vec<u8>> {
    let mut package = Package::read(bytes)?;
    (mutation.change)(&mut package);
    package.write()
}

fn export_outcome(spec: &Spec, bytes: &[u8]) -> Vec<String> {
    match export::validate(spec, &fixture::model(spec), None, bytes) {
        Ok(findings) => findings.differences,
        Err(error) => vec![format!("{error:#}")],
    }
}

/// The digest is recalculated, so a change must be caught by its content.
fn reference_outcome(spec: &Spec, bytes: &[u8]) -> Vec<String> {
    let mut spec = spec.clone();
    spec.reference.sha256 = fixture::digest(bytes);
    match reference::validate(&spec, &fixture::model(&spec), bytes) {
        Ok(findings) => findings.differences,
        Err(error) => vec![format!("{error:#}")],
    }
}

fn run(
    mutations: Vec<Mutation>,
    control: &[u8],
    outcome: impl Fn(&[u8]) -> Vec<String>,
) -> Result<()> {
    assert_eq!(outcome(control), [""; 0], "unmodified control");
    // Rewriting the package without a change must not matter.
    assert_eq!(outcome(&Package::read(control)?.write()?), [""; 0]);
    let total = mutations.len();
    let mut accepted = Vec::new();
    for mutation in mutations {
        let found = outcome(&apply(control, &mutation)?);
        println!(
            "{} · {} · {}",
            if found.is_empty() {
                "ACCEPTED"
            } else {
                "rejected"
            },
            mutation.name,
            found.first().map_or("", String::as_str)
        );
        if found.is_empty() {
            accepted.push(mutation.name);
        }
        assert!(
            found.iter().any(|reason| reason.contains(mutation.because)) || found.is_empty(),
            "{} was rejected for another reason: {found:?}",
            mutation.name
        );
    }
    assert_eq!(accepted, [""; 0], "unauthorized changes accepted");
    println!("{total} mutations rejected");
    Ok(())
}

#[test]
fn rejects_every_export_mutation() -> Result<()> {
    let spec = spec();
    run(export_mutations(), &control(&spec), |bytes| {
        export_outcome(&spec, bytes)
    })
}

#[test]
fn rejects_every_reference_mutation() -> Result<()> {
    let spec = spec();
    run(
        reference_mutations(),
        &fixture::reference(&spec)?,
        |bytes| reference_outcome(&spec, bytes),
    )
}

#[test]
fn requires_the_reviewed_reference_file() -> Result<()> {
    let spec = spec();
    let bytes = fixture::reference(&spec)?;
    let findings = reference::validate(&spec, &fixture::model(&spec), &bytes)?;
    assert_eq!(findings.differences.len(), 1, "{:?}", findings.differences);
    assert!(findings.differences[0].contains("SHA-256"));
    Ok(())
}

#[test]
fn accepts_mathematically_equivalent_formulas() -> Result<()> {
    let spec = spec();
    let control = control(&spec);
    let book = Book::read(&control)?;
    let row = find_row(&book, UM, &[(0, "2026-01"), (1, "42"), (9, "A")]);
    let subtotal = find_row(&book, UM, &[(0, "2026-01"), (2, "Subtotal")]);
    let um = find_row(&book, TOTALS, &[(1, FIRST)]);
    let divisor = find_row(&book, README, &[(0, "Divisor mensal")]);
    let n = row + 1;
    let addends: Vec<_> = (6..=subtotal).map(|row| format!("H{row}")).collect();
    for (name, sheet, row, col, formula) in [
        ("reordered factors", UM, row, 7, format!("F{n}*E{n}")),
        ("PRODUCT", UM, row, 7, format!("PRODUCT(E{n},F{n})")),
        ("conditional", UM, row, 7, format!("IF(F{n}=1,E{n},0)")),
        ("direct switch", UM, row, 7, {
            let rule = find_row(&book, RULES, &[(0, "42"), (1, "A")]);
            format!("E{n}*Rubricas!$D${}", rule + 1)
        }),
        (
            "addition instead of SUM",
            UM,
            subtotal,
            7,
            addends.join("+"),
        ),
        (
            "SUMPRODUCT subtotal",
            UM,
            subtotal,
            7,
            format!("SUMPRODUCT(E6:E{subtotal},F6:F{subtotal})"),
        ),
        (
            "divisor from the metadata",
            TOTALS,
            um,
            9,
            format!("G{}/'Leia-me'!$B${}", um + 1, divisor + 1),
        ),
        (
            "redundant parentheses",
            PERCENTAGE,
            um,
            5,
            format!("(D{0})*(E{0})", um + 1),
        ),
    ] {
        let mut package = Package::read(&control)?;
        package.formula(sheet, row, col, &formula);
        assert_eq!(export_outcome(&spec, &package.write()?), [""; 0], "{name}");
    }
    Ok(())
}

#[test]
fn tolerates_only_the_documented_binary_residue_in_an_export() -> Result<()> {
    let spec = spec();
    let control = control(&spec);
    let row = find_row(
        &Book::read(&control)?,
        UM,
        &[(0, "2026-01"), (1, "42"), (9, "A")],
    );
    let mut package = Package::read(&control)?;
    package.stored(UM, row, 4, "20.100000000000005");
    assert_eq!(export_outcome(&spec, &package.write()?), [""; 0]);
    Ok(())
}

/// The expected interval never comes from the workbook. Reports that are
/// internally correct for another interval or setting are not acceptable.
#[test]
fn rejects_correct_reports_for_other_settings() -> Result<()> {
    let specs = fixture::specs();
    let spec = &specs["inclusive"];
    let query = spec.query()?;
    let variants: [(&str, Box<dyn Fn(&mut module_esocial::consultation::Query)>); 5] = [
        (
            "additional competence",
            Box::new(|q| q.first = "2025-12".into()),
        ),
        (
            "missing last competence",
            Box::new(|q| q.last = "2026-02".into()),
        ),
        (
            "missing first competence",
            Box::new(|q| q.first = "2026-02".into()),
        ),
        (
            "shifted interval",
            Box::new(|q| {
                q.first = "2025-12".into();
                q.last = "2026-02".into();
            }),
        ),
        (
            "other divisor method",
            Box::new(|q| q.average_method = module_esocial::consultation::AverageMethod::Elapsed),
        ),
    ];
    for (name, change) in variants {
        let mut other = query.clone();
        change(&mut other);
        let bytes = fixture::export(spec, &other)?;
        assert!(!export_outcome(spec, &bytes).is_empty(), "{name}");
        // A generated workbook is never accepted as the reference either.
        assert!(!reference_outcome(spec, &bytes).is_empty(), "{name}");
    }
    let elapsed = &specs["elapsed"];
    let bytes = fixture::export(elapsed, &elapsed.query()?)?;
    assert_eq!(export_outcome(elapsed, &bytes), [""; 0]);
    assert!(!export_outcome(spec, &bytes).is_empty());
    Ok(())
}

#[test]
fn rejects_a_wrong_application_report() -> Result<()> {
    let spec = spec();
    let model = fixture::model(&spec);
    let query = spec.query()?;
    let check = |change: &dyn Fn(&mut module_esocial::consultation::CompleteReport)| {
        let mut report = fixture::report(&spec, &query).unwrap();
        change(&mut report);
        super::application::validate(&model, &report)
            .unwrap()
            .differences
    };
    assert_eq!(check(&|_| {}), [""; 0]);
    let cent = module_esocial::model::Decimal::new(1, 2);
    let changes: [(
        &str,
        &dyn Fn(&mut module_esocial::consultation::CompleteReport),
    ); 9] = [
        ("total", &|r| {
            r.summary.totals.as_mut().unwrap().value += cent
        }),
        ("worker hours", &|r| {
            r.summary.workers[0].totals.as_mut().unwrap().hours += cent
        }),
        ("average", &|r| {
            r.summary.average.as_mut().unwrap().value += cent
        }),
        ("additional", &|r| {
            r.summary.percentage.as_mut().unwrap().additional += cent
        }),
        ("divisor", &|r| r.summary.monthly_divisor = 2),
        ("month absent", &|r| {
            r.summary.workers[1].months[0].figures = None
        }),
        ("rubric", &|r| {
            r.summary.rubric_totals.values_mut().next().unwrap().hours += cent
        }),
        ("raw value", &|r| {
            r.worker_lines.values_mut().next().unwrap()[0].raw_value += cent
        }),
        ("inclusion", &|r| {
            r.worker_lines.values_mut().next().unwrap()[0].count_hours ^= true
        }),
    ];
    for (name, change) in changes {
        assert!(!check(change).is_empty(), "{name}");
    }
    Ok(())
}

#[test]
fn the_fictional_source_matches_figures_added_up_by_hand() -> Result<()> {
    for spec in fixture::specs().values() {
        let model = fixture::model(spec);
        let mut findings = super::findings::Findings::default();
        model.compare_expected(spec, &mut findings)?;
        assert_eq!(findings.differences, [""; 0]);
        let value = model.measure(&Measure::Considered(
            FIRST.into(),
            "2026-01".into(),
            model.keys[0].clone(),
            super::model::Unit::Value,
        ))?;
        assert_eq!(value.to_string(), "20.10");
    }
    Ok(())
}

#[test]
fn refuses_source_items_without_a_reviewed_rubric_table() -> Result<()> {
    let spec = spec();
    for table in ["C", ""] {
        let mut items = fixture::items("2026-01", "2026-03");
        items[2].table = table.into();
        let mut findings = super::findings::Findings::default();
        super::model::Model::build(&spec, &items, &mut findings)?;
        assert_eq!(findings.differences.len(), 1, "{table}");
    }
    Ok(())
}

#[test]
fn a_specification_must_be_complete_and_explicit() {
    let text = fixture::spec_text();
    assert!(super::spec::read(text).is_ok());
    for field in [
        "\"status\": null, ",
        "\"catalog_id\": null,",
        "\"first\": \"2026-01\", ",
        "\"overrides\": []",
        "\"sha256\": \"\", ",
        "\"source_tables\": [\"A\", \"B\"],",
    ] {
        let changed = text
            .replace(field, "")
            .replace("\"0.045\", \n", "\"0.045\"\n");
        assert_ne!(text, changed, "{field}");
        assert!(super::spec::read(&changed).is_err(), "{field}");
    }
    for (from, to) in [
        ("\"status\": null", "\"status\": \"active\""),
        ("\"matricula\": \"\"", "\"matricula\": \"0001\""),
        ("\"group\": \"person\"", "\"group\": \"relationship\""),
        ("\"last\": \"2026-03\"", "\"last\": \"2025-03\""),
        ("\"divisor\": 3,", "\"divisor\": 3, \"typo\": 1,"),
    ] {
        assert!(super::spec::read(&text.replace(from, to)).is_err(), "{to}");
    }
}
