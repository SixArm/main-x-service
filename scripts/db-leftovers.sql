-- What `db down` of every migration must not leave behind, one row each:
-- relations, functions and enum or domain types in `public`. Objects owned
-- by an extension, sqlx's own bookkeeping table and the job-queue tables axa
-- creates itself at `db migrate` are not the migrations'.
select 'relation ' || c.relname
from pg_class c
join pg_namespace s on s.oid = c.relnamespace
where s.nspname = 'public'
  and c.relname not like '\_sqlx%'
  and c.relname !~ '^axa_(queue|schedule|job_acts)(_|$)'
  and not exists (select 1 from pg_depend d where d.objid = c.oid and d.deptype = 'e')
union all
select 'function ' || p.proname
from pg_proc p
join pg_namespace s on s.oid = p.pronamespace
where s.nspname = 'public'
  and p.proname !~ '^axa_(queue|schedule|job_acts)_'
  and not exists (select 1 from pg_depend d where d.objid = p.oid and d.deptype = 'e')
union all
select 'type ' || t.typname
from pg_type t
join pg_namespace s on s.oid = t.typnamespace
where s.nspname = 'public'
  and t.typtype in ('e', 'd')
  and not exists (select 1 from pg_depend d where d.objid = t.oid and d.deptype = 'e');
