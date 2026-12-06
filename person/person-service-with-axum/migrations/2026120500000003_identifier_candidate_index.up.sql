-- Look up persons by a shared tax ID, identifier or document number (AUD-M17).
CREATE INDEX IF NOT EXISTS idx_persons_tax_id_key
    ON persons (LOWER(REGEXP_REPLACE(tax_id, '[^0-9A-Za-z]', '', 'g')));
CREATE INDEX IF NOT EXISTS idx_person_identifiers_value_key
    ON person_identifiers (LOWER(REGEXP_REPLACE(value, '[^0-9A-Za-z]', '', 'g')));
CREATE INDEX IF NOT EXISTS idx_person_documents_number_key
    ON person_documents (LOWER(REGEXP_REPLACE(number, '[^0-9A-Za-z]', '', 'g')));
