.SUFFIXES: .o .c .y .l .a .sh

.SCCS_GET:
	sccs $(SCCSFLAGS) get $(SCCSGETFLAGS) "$@"

.c:
	$(CC) $(CFLAGS) $(LDFLAGS) -o $@ $<

.sh:
	cp "$<" "$@"
	chmod a+x "$@"

.c.o:
	$(CC) $(CFLAGS) -c $<

.o.a:
	$(AR) $(ARFLAGS) "$@" "$<"

.c.a:
	$(CC) -c $(CFLAGS) $<
	$(AR) $(ARFLAGS) "$@" "$*.o"
	rm -f "$*.o"

.y.c:
	$(YACC) $(YFLAGS) $<
	mv y.tab.c $@

.l.c:
	$(LEX) $(LFLAGS) $<
	mv lex.yy.c $@

.y.o:
	$(YACC) $(YFLAGS) $<
	$(CC) $(CFLAGS) -c y.tab.c
	rm -f y.tab.c
	mv y.tab.o $@

.l.o:
	$(LEX) $(LFLAGS) $<
	$(CC) $(CFLAGS) -c lex.yy.c
	rm -f lex.yy.c
	mv lex.yy.o $@
