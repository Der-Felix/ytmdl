cand AS (SELECT u.id,u.w AS weight FROM unnest($3::text[],$4::float8[]) AS u(id,w))
