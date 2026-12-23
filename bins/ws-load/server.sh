#!/bin/sh
# Says what this server did for $1 seconds: `ws-load run` starts it beside its
# people, here and through ssh on the database's server. With psql and
# DATABASE_URL it also says what the database did, with pg_stat_statements:
# docs/load-tests.md says how the role may count. What the database refuses is
# printed, and the rest goes on.
set -eu
query() { psql "$DATABASE_URL" -qAtX -F ' | ' -c "$1" 2>&1 || true; }
cpu() { awk '/^cpu / { print $2 + $3 + $4 + $7 + $8 + $9, $2 + $3 + $4 + $5 + $6 + $7 + $8 + $9 }' /proc/stat; }
# The time each process had so far: its id, its ticks and its name.
processes() { cat /proc/[0-9]*/stat 2>/dev/null | sed -E 's/^([0-9]+) \((.*)\) /\1 \2\t/' |
    awk -F '\t' '{ split($2, after, " "); id = $1; sub(/ .*/, "", id); sub(/^[0-9]+ /, "", $1); gsub(/ /, "_", $1)
        print id, after[12] + after[13], $1 }'; }
database=${DATABASE_URL:+yes}
command -v psql >/dev/null || database=
[ -z "$database" ] || query 'CREATE EXTENSION IF NOT EXISTS pg_stat_statements' | grep -v NOTICE || true
[ -z "$database" ] || query 'SELECT pg_stat_statements_reset(0, oid) FROM pg_database
    WHERE datname = current_database()' | grep ERROR || true
before=$(cpu)
busy=$(processes)
sleep $(($1 / 2))
# In the middle: the connections.
[ -z "$database" ] || connections=$(query "SELECT count(*), count(*) FILTER (WHERE state = 'active'),
    count(*) FILTER (WHERE wait_event_type = 'Lock') FROM pg_stat_activity WHERE datname = current_database()")
sleep $(($1 - $1 / 2))
echo "$before $(cpu)" | awk -v n="$(nproc)" '{ printf "Processor: %d%% of %d cores\n", ($3 - $1) * 100 / ($4 - $2), n }'
awk '/^MemTotal/ { all = $2 } /^MemAvailable/ { printf "Memory: %d of %d MiB\n", (all - $2) / 1024, all / 1024 }' /proc/meminfo
echo 'Processes that took the most, of all cores:'
{ echo "$busy"; echo; processes; } | awk -v all="$(($1 * $(getconf CLK_TCK) * $(nproc)))" '
    NF == 0 { after = 1; next }
    !after { had[$1] = $2; next }
    { took[$3] += $2 - had[$1] }
    END { for (name in took) if (took[name] > 0) printf "%.1f%% %s\n", took[name] * 100 / all, name }' | sort -rn | head -n 6
[ -n "$database" ] || exit 0
echo "Connections, at work, waiting for a lock: $connections"
echo 'Statements that took the most time: total ms | calls | mean ms | text'
query "SELECT total_exec_time::bigint, calls, mean_exec_time::numeric(9, 2),
    left(regexp_replace(query, '\s+', ' ', 'g'), 200) FROM pg_stat_statements
    WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) AND query !~ 'pg_stat'
    ORDER BY total_exec_time DESC LIMIT 10"
