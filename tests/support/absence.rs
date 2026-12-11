pub(super) fn originals() -> Vec<String> {
    let payroll = super::synthetic::REMUNERATION
        .replace("<pay:ideEvento>", "<pay:ideEvento><pay:tpAmb>1</pay:tpAmb>")
        .replace(
            "<pay:idePeriodo>",
            "<pay:idePeriodo><pay:perRef>2025-12</pay:perRef>",
        )
        .replace(
            "<pay:vrRubr>20.00</pay:vrRubr>",
            "<pay:vrRubr>0.00</pay:vrRubr>",
        );
    vec![
        payroll,
        event("A", "9001", "00000000", "1", None, &start("2026-01-25")),
        event("B", "9001", "00000000", "1", None, &end("2026-02-05")),
        event("C", "9001", "00000000", "1", None, &start("2026-04-01")),
        event(
            "D",
            "9002",
            "00000000",
            "1",
            None,
            &(start("2026-02-03") + &end("2026-02-04")),
        ),
        event(
            "E",
            "9002",
            "00000000",
            "1",
            None,
            &(start("2026-03-01") + &end("2026-03-03")),
        ),
        event("F", "9003", "00000000", "1", None, &end("2026-02-01")),
        event("G", "9004", "00000000", "1", None, &start("2026-03-10")),
        event("H", "9004", "00000000", "1", None, &start("2026-03-15")),
        event("I", "9004", "00000000", "1", None, &end("2026-03-20")),
        event("J", "9005", "00000000", "1", None, &start("2026-05-01")),
        event("K", "9005", "00000000", "1", None, &end("2026-05-03")),
        event("L", "9005", "00000000", "1", None, &end("2026-05-06")),
        event("A", "9001", "00000000", "2", None, &start("2026-01-11")),
        event("A", "9001", "00000001", "1", None, &start("2026-01-10")),
    ]
}
pub(super) fn corrections() -> Vec<String> {
    vec![
        event("B2", "9001", "00000000", "1", Some("B"), &end("2026-02-10")),
        event(
            "A2",
            "9001",
            "00000000",
            "1",
            Some("A"),
            &start("2026-01-26"),
        ),
        envelope(
            "REM-E",
            "evtExclusao",
            "00000000",
            "1",
            "<indRetif>1</indRetif>",
            "<infoExclusao><tpEvento>S-2230</tpEvento><nrRecEvt>R-E</nrRecEvt>
              <ideTrabalhador><cpfTrab>00000000000</cpfTrab></ideTrabalhador></infoExclusao>",
        ),
    ]
}
fn start(date: &str) -> String {
    format!("<iniAfastamento><dtIniAfast>{date}</dtIniAfast><codMotAfast>15</codMotAfast>
      <perAquis><dtInicio>2024-01-01</dtInicio><dtFim>2024-12-30</dtFim></perAquis></iniAfastamento>")
}
fn end(date: &str) -> String {
    format!("<fimAfastamento><dtTermAfast>{date}</dtTermAfast></fimAfastamento>")
}
fn event(
    id: &str,
    mat: &str,
    employer: &str,
    env: &str,
    reference: Option<&str>,
    data: &str,
) -> String {
    let identification = reference.map_or_else(
        || "<indRetif>1</indRetif>".to_string(),
        |prev| format!("<indRetif>2</indRetif><nrRecibo>R-{prev}</nrRecibo>"),
    );
    envelope(id,"evtAfastTemp",employer,env,&identification,&format!(
        "<ideVinculo><cpfTrab>00000000000</cpfTrab><matricula>{mat}</matricula></ideVinculo><infoAfastamento>{data}</infoAfastamento>"
    ))
}
fn envelope(
    id: &str,
    tag: &str,
    employer: &str,
    env: &str,
    identification: &str,
    data: &str,
) -> String {
    format!("<eSocial><retornoProcessamentoDownload><evento><eSocial xmlns=\"urn:synthetic:layout:S-1.3\">
      <{tag} Id=\"{id}\"><ideEvento>{identification}<tpAmb>{env}</tpAmb></ideEvento>
      <ideEmpregador><tpInsc>1</tpInsc><nrInsc>{employer}</nrInsc></ideEmpregador>{data}</{tag}>
      </eSocial></evento><recibo><eSocial><retornoEvento Id=\"{id}\"><processamento><cdResposta>201</cdResposta></processamento>
      <recibo><nrRecibo>R-{id}</nrRecibo></recibo></retornoEvento></eSocial></recibo></retornoProcessamentoDownload></eSocial>")
}
