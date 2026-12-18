set -e
awk 'BEGIN { printf "math %.2f\n", sqrt(20); print 123.5 + 2.5 }'
awk -F: -v pattern='^a' -f /sum.awk /data
awk -v path=/data 'BEGIN { while ((getline line < path) > 0) ++n; close(path); print n }'
awk 'BEGIN { print "hello" > "/tmp/message"; close("/tmp/message"); while ((getline line < "/tmp/message") > 0) print line }'
awk 'BEGIN { cmd = "echo pipe"; if ((cmd | getline line) != 1) exit 1; print line; if (close(cmd) != 0) exit 1 }'
if awk 'BEGIN { exit 7 }'; then exit 90; else test "$?" -eq 7; fi
LC_ALL=C.UTF-8 awk '{ print length($0), substr($0, 2, 1) }' /utf8
echo awk-ok
