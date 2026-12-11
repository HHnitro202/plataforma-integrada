-- Reviews recorded before E3.1 have no known calculation settings.
ALTER TABLE esocial.payroll_average_revisions
  ADD COLUMN calculation_basis jsonb
  CHECK (calculation_basis IS NULL OR jsonb_typeof(calculation_basis) = 'object');
