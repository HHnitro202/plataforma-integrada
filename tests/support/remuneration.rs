//! Fictional inputs shared by the eSocial unit and HTTP tests.

pub const REMUNERATION: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<eSocial xmlns="urn:synthetic:download">
  <retornoProcessamentoDownload>
    <evento>
      <pay:eSocial xmlns:pay="urn:synthetic:remuneration">
        <pay:evtRemun Id="SYNTH-REMUN-1">
          <pay:ideEvento>
            <pay:indRetif>1</pay:indRetif>
            <pay:indApuracao>1</pay:indApuracao>
            <pay:perApur>2026-01</pay:perApur>
          </pay:ideEvento>
          <pay:ideEmpregador>
            <pay:tpInsc>1</pay:tpInsc>
            <pay:nrInsc>00000000</pay:nrInsc>
          </pay:ideEmpregador>
          <pay:ideTrabalhador><pay:cpfTrab>00000000000</pay:cpfTrab></pay:ideTrabalhador>
          <pay:dmDev>
            <pay:infoPerApur>
              <pay:ideEstabLot>
                <pay:remunPerApur>
                  <pay:matricula>9001</pay:matricula>
                  <pay:itensRemun>
                    <pay:codRubr>42</pay:codRubr><pay:ideTabRubr>TAB-A</pay:ideTabRubr>
                    <pay:qtdRubr>0.10</pay:qtdRubr><pay:fatorRubr>1.50</pay:fatorRubr><pay:vrRubr>0.10</pay:vrRubr>
                  </pay:itensRemun>
                  <pay:itensRemun>
                    <pay:codRubr>42</pay:codRubr><pay:ideTabRubr>TAB-B</pay:ideTabRubr>
                    <pay:qtdRubr>0.20</pay:qtdRubr><pay:vrRubr>0.20</pay:vrRubr>
                  </pay:itensRemun>
                  <pay:itensRemun>
                    <pay:codRubr>94</pay:codRubr><pay:ideTabRubr>TAB-A</pay:ideTabRubr>
                    <pay:vrRubr>0.70</pay:vrRubr>
                  </pay:itensRemun>
                  <pay:itensRemun>
                    <pay:codRubr>22</pay:codRubr><pay:ideTabRubr>TAB-A</pay:ideTabRubr>
                    <pay:qtdRubr>12.25</pay:qtdRubr><pay:vrRubr>0.11</pay:vrRubr>
                  </pay:itensRemun>
                </pay:remunPerApur>
              </pay:ideEstabLot>
              <pay:ideEstabLot>
                <pay:remunPerApur>
                  <pay:matricula>9002</pay:matricula>
                  <pay:itensRemun>
                    <pay:codRubr>42</pay:codRubr><pay:ideTabRubr>TAB-B</pay:ideTabRubr>
                    <pay:qtdRubr>8.50</pay:qtdRubr><pay:vrRubr>20.00</pay:vrRubr>
                  </pay:itensRemun>
                </pay:remunPerApur>
              </pay:ideEstabLot>
            </pay:infoPerApur>
            <pay:infoPerAnt>
              <pay:ideADC><pay:idePeriodo><pay:ideEstabLot><pay:remunPerAnt>
                <pay:matricula>9001</pay:matricula>
                <pay:itensRemun>
                  <pay:codRubr>42</pay:codRubr><pay:ideTabRubr>TAB-A</pay:ideTabRubr>
                  <pay:qtdRubr>99.00</pay:qtdRubr><pay:vrRubr>999.00</pay:vrRubr>
                </pay:itensRemun>
              </pay:remunPerAnt></pay:ideEstabLot></pay:idePeriodo></pay:ideADC>
            </pay:infoPerAnt>
          </pay:dmDev>
        </pay:evtRemun>
      </pay:eSocial>
    </evento>
    <recibo>
      <eSocial xmlns="urn:synthetic:receipts">
        <retornoEvento Id="SYNTH-REMUN-1">
          <processamento><cdResposta>201</cdResposta></processamento>
          <recibo>
            <nrRecibo>SYNTH-R-1</nrRecibo>
            <rubricas>
              <rubrica cdR="42" idT="TAB-A" ntR="1003"/>
              <rubrica cdR="42" idT="TAB-A" ntR="1003"/>
              <rubrica cdR="42" idT="TAB-B" ntR="1004"/>
              <rubrica cdR="42" idT="OTHER" ntR="9999"/>
              <rubrica cdR="94" idT="TAB-A" ntR="1012"/>
            </rubricas>
          </recibo>
        </retornoEvento>
      </eSocial>
    </recibo>
  </retornoProcessamentoDownload>
</eSocial>
"#;

pub const EXCLUSION: &str = r#"<eSocial xmlns="urn:synthetic:download">
  <retornoProcessamentoDownload>
    <evento>
      <eSocial xmlns="urn:synthetic:exclusion">
        <evtExclusao Id="SYNTH-EXCLUSION-1">
          <ideEvento><tpAmb>2</tpAmb></ideEvento>
          <ideEmpregador><tpInsc>1</tpInsc><nrInsc>00000000</nrInsc></ideEmpregador>
          <infoExclusao>
            <tpEvento>S-1200</tpEvento>
            <nrRecEvt>SYNTH-R-1</nrRecEvt>
            <ideTrabalhador><cpfTrab>00000000000</cpfTrab></ideTrabalhador>
            <ideFolhaPagto><indApuracao>1</indApuracao><perApur>2026-01</perApur></ideFolhaPagto>
          </infoExclusao>
        </evtExclusao>
      </eSocial>
    </evento>
    <recibo>
      <eSocial xmlns="urn:synthetic:receipts">
        <retornoEvento Id="SYNTH-EXCLUSION-1">
          <processamento><cdResposta>201</cdResposta></processamento>
          <recibo><nrRecibo>SYNTH-EX-R-1</nrRecibo></recibo>
        </retornoEvento>
      </eSocial>
    </recibo>
  </retornoProcessamentoDownload>
</eSocial>
"#;

pub fn remuneration_zip() -> Vec<u8> {
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file("monthly-remuneration.xml", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(REMUNERATION.as_bytes()).unwrap();
    archive.finish().unwrap().into_inner()
}
