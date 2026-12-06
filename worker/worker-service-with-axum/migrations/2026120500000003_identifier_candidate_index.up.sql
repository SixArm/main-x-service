-- Look up workers by a shared tax ID, identifier or document number (AUD-M17).
CREATE INDEX IF NOT EXISTS idx_workers_tax_id_key
    ON workers (LOWER(REGEXP_REPLACE(tax_id, '[^0-9A-Za-z]', '', 'g')));
CREATE INDEX IF NOT EXISTS idx_worker_identifiers_value_key
    ON worker_identifiers (LOWER(REGEXP_REPLACE(value, '[^0-9A-Za-z]', '', 'g')));
CREATE INDEX IF NOT EXISTS idx_worker_documents_number_key
    ON worker_documents (LOWER(REGEXP_REPLACE(number, '[^0-9A-Za-z]', '', 'g')));
