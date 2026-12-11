use super::{eligibility::Eligibility, periods::EndSource, *};

fn day(value: &str) -> NaiveDate {
    value.parse().unwrap()
}

fn employment() -> Employment {
    Employment {
        admissao: Some(day("2024-04-20")),
        desligamento: None,
        desligamento_sem_data: false,
    }
}

fn vacation() -> AbsenceEvidence {
    AbsenceEvidence {
        inicio: day("2025-05-05"),
        termino: Some(day("2025-06-03")),
        documento_inicio: "inicio-ficticio".into(),
        documento_termino: Some("termino-ficticio".into()),
        evidencia: AbsenceDetails {
            reason: Some("15".into()),
            entitlement_start: Some(day("2024-04-20")),
            entitlement_end: None,
        },
    }
}

fn month(
    competencia: &str,
    remuneracao: PayrollEvidence,
    afastamentos: Vec<AbsenceEvidence>,
) -> MonthEvidence {
    MonthEvidence {
        competencia: competencia.into(),
        remuneracao,
        afastamentos,
        afastamento_a_revisar: false,
    }
}

fn review(
    start: &str,
    end: &str,
    reference: &str,
    link: Employment,
    evidence: &[MonthEvidence],
) -> Assessment {
    assess(
        CalculationWindow::new(day(start), day(end)).unwrap(),
        day(reference),
        link,
        ReviewPolicy::RevisaoDocumentalV1,
        evidence,
    )
}

#[test]
fn vacation_crosses_competences_and_preserves_three_independent_periods() {
    use PayrollEvidence::*;
    let evidence = [
        month("2025-05", RemuneracaoExistente, vec![vacation()]),
        month("2025-06", ValorZeroExplicito, vec![vacation()]),
    ];
    let result = review(
        "2025-04-20",
        "2025-06-30",
        "2025-05-05",
        employment(),
        &evidence,
    );
    assert_eq!(result.periodo_calculo.inicio, day("2025-04-20"));
    let entitlement = result.sugestao_ferias.periodo_aquisitivo.unwrap();
    assert_eq!(entitlement.inicio, day("2024-04-20"));
    assert_eq!(entitlement.fim, Some(day("2025-04-19")));
    assert_eq!(entitlement.origem_fim, EndSource::SugeridoUmAno);
    let gozo = result.sugestao_ferias.periodo_gozo.unwrap();
    assert_eq!(
        (gozo.inicio, gozo.fim),
        (day("2025-05-05"), Some(day("2025-06-03")))
    );
    assert_eq!(result.competencias[0].dias.dias_na_janela, 11);
    assert_eq!(
        result.competencias[0].remuneracao,
        SemInformacaoDaCompetencia
    );
    assert_eq!(result.competencias[1].dias.dias_de_ferias_documentadas, 27);
    assert_eq!(result.competencias[2].dias.dias_de_ferias_documentadas, 3);
    assert_eq!(
        result.competencias[1].elegibilidade_preliminar,
        Eligibility::Candidata
    );
    assert_eq!(result.competencias[2].remuneracao, ValorZeroExplicito);
    assert_eq!(
        result.competencias[2].elegibilidade_preliminar,
        Eligibility::Candidata
    );
}

#[test]
fn calendar_days_are_clipped_by_window_and_employment_with_inclusive_boundaries() {
    let mut link = employment();
    link.admissao = Some(day("2025-05-09"));
    link.desligamento = Some(day("2025-05-11"));
    let result = review(
        "2025-05-08",
        "2025-05-12",
        "2025-05-10",
        link,
        &[month(
            "2025-05",
            PayrollEvidence::RemuneracaoExistente,
            vec![vacation()],
        )],
    );
    let days = &result.competencias[0].dias;
    assert_eq!(
        (
            days.dias_na_janela,
            days.dias_na_vigencia_cadastrada,
            days.dias_fora_da_vigencia,
            days.dias_de_ferias_documentadas
        ),
        (5, 3, 2, 3)
    );
    let outside = review("2025-05-12", "2025-05-12", "2025-05-12", link, &[]);
    assert_eq!(
        outside.competencias[0].elegibilidade_preliminar,
        Eligibility::ForaDaVigencia
    );
}

#[test]
fn an_open_absence_or_uncertain_employment_does_not_imply_worked_days() {
    let mut open = vacation();
    open.termino = None;
    let data = [month(
        "2025-05",
        PayrollEvidence::RemuneracaoExistente,
        vec![open],
    )];
    let result = review(
        "2025-05-01",
        "2025-05-10",
        "2025-05-05",
        employment(),
        &data,
    );
    let may = &result.competencias[0];
    assert_eq!(may.dias.dias_de_ferias_documentadas, 0);
    assert_eq!(may.dias.dias_com_afastamento_indeterminado, 6);
    assert_eq!(may.elegibilidade_preliminar, Eligibility::EmRevisao);
    assert!(result.sugestao_ferias.periodo_gozo.unwrap().fim.is_none());
    assert!(review(
        "2025-05-01",
        "2025-05-10",
        "2025-05-06",
        employment(),
        &data
    )
    .sugestao_ferias
    .periodo_gozo
    .is_none());
    let link = Employment {
        admissao: None,
        desligamento: Some(day("2025-05-08")),
        desligamento_sem_data: false,
    };
    let result = review("2025-05-01", "2025-05-10", "2025-05-05", link, &data);
    assert_eq!(
        result.competencias[0].dias.dias_com_vigencia_indeterminada,
        8
    );
    assert_eq!(result.competencias[0].dias.dias_fora_da_vigencia, 2);

    let link = Employment {
        desligamento_sem_data: true,
        ..employment()
    };
    let result = review("2025-05-01", "2025-05-10", "2025-05-05", link, &data);
    assert_eq!(
        result.competencias[0].dias.dias_com_vigencia_indeterminada,
        10
    );
}

#[test]
fn overlapping_vacations_do_not_gain_a_suggested_period_or_double_count_days() {
    let mut other = vacation();
    other.inicio = day("2025-05-07");
    let result = review(
        "2025-05-05",
        "2025-05-08",
        "2025-05-08",
        employment(),
        &[month(
            "2025-05",
            PayrollEvidence::RemuneracaoExistente,
            vec![vacation(), other],
        )],
    );
    assert!(result.sugestao_ferias.periodo_gozo.is_none());
    assert!(result.sugestao_ferias.periodo_aquisitivo.is_none());
    let may = &result.competencias[0];
    assert_eq!(may.dias.dias_de_ferias_documentadas, 2);
    assert_eq!(may.dias.dias_com_afastamento_indeterminado, 2);
    assert_eq!(may.elegibilidade_preliminar, Eligibility::EmRevisao);
}

#[test]
fn explicit_entitlement_end_is_preserved_and_leap_day_is_not_guessed() {
    let mut leave = vacation();
    leave.evidencia.entitlement_start = Some(day("2024-02-29"));
    let run = |leave| {
        review(
            "2025-04-20",
            "2025-04-30",
            "2025-05-10",
            employment(),
            &[month(
                "2025-05",
                PayrollEvidence::SemInformacaoDaCompetencia,
                vec![leave],
            )],
        )
    };
    assert_eq!(
        run(leave.clone())
            .sugestao_ferias
            .periodo_aquisitivo
            .unwrap()
            .origem_fim,
        EndSource::Indeterminado
    );
    leave.evidencia.entitlement_end = Some(day("2025-02-28"));
    let explicit = run(leave.clone())
        .sugestao_ferias
        .periodo_aquisitivo
        .unwrap();
    assert_eq!(explicit.fim, Some(day("2025-02-28")));
    assert_eq!(explicit.origem_fim, EndSource::Declarado);
    leave.evidencia.entitlement_start = None;
    assert!(run(leave).sugestao_ferias.periodo_aquisitivo.is_none());
}

#[test]
fn coverage_gaps_and_pending_evidence_have_distinct_reasons() {
    use PayrollEvidence::*;
    let mut pending = month("2025-07", RemuneracaoExistente, vec![]);
    pending.afastamento_a_revisar = true;
    let data = [
        month("2025-04", SemRemuneracaoPublicadaDoVinculo, vec![]),
        month("2025-06", EvidenciaInsuficienteOuConflitante, vec![]),
        pending,
    ];
    let result = review(
        "2025-04-20",
        "2025-07-20",
        "2025-05-05",
        employment(),
        &data,
    );
    let months = &result.competencias;
    assert_eq!(
        months.iter().map(|m| m.remuneracao).collect::<Vec<_>>(),
        [
            SemRemuneracaoPublicadaDoVinculo,
            SemInformacaoDaCompetencia,
            EvidenciaInsuficienteOuConflitante,
            RemuneracaoExistente
        ]
    );
    assert!(months
        .iter()
        .all(|m| m.elegibilidade_preliminar == Eligibility::EmRevisao));
    assert_eq!(
        months
            .iter()
            .map(|m| m.explicacao)
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    assert!(months[3].afastamento_a_revisar);
}

#[test]
fn sixty_competences_are_supported_without_truncation() {
    let window = CalculationWindow::new(day("2020-01-31"), day("2024-12-01")).unwrap();
    assert_eq!(window.months().len(), 60);
    assert!(CalculationWindow::new(day("2020-01-31"), day("2025-01-01")).is_none());
    assert!(CalculationWindow::new(day("2025-01-02"), day("2025-01-01")).is_none());
    assert_eq!(
        CalendarMonth::containing(day("2024-02-20")).dates().fim,
        day("2024-02-29")
    );
}
