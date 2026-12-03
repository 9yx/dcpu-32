#ifndef _LIBINTL_H
#define _LIBINTL_H

#include <locale.h>

#ifdef __cplusplus
extern "C" {
#endif

char *textdomain(const char *domainname);
char *bindtextdomain(const char *domainname, const char *dirname);
char *bind_textdomain_codeset(const char *domainname, const char *codeset);

char *gettext(const char *msgid);
char *dgettext(const char *domainname, const char *msgid);
char *dcgettext(const char *domainname, const char *msgid, int category);
char *gettext_l(const char *msgid, locale_t locale);
char *dgettext_l(const char *domainname, const char *msgid, locale_t locale);
char *dcgettext_l(const char *domainname, const char *msgid, int category, locale_t locale);

char *ngettext(const char *msgid, const char *msgid_plural, unsigned long n);
char *dngettext(const char *domainname, const char *msgid, const char *msgid_plural, unsigned long n);
char *dcngettext(const char *domainname, const char *msgid, const char *msgid_plural, unsigned long n, int category);
char *ngettext_l(const char *msgid, const char *msgid_plural, unsigned long n, locale_t locale);
char *dngettext_l(const char *domainname, const char *msgid, const char *msgid_plural, unsigned long n, locale_t locale);
char *dcngettext_l(const char *domainname, const char *msgid, const char *msgid_plural, unsigned long n, int category, locale_t locale);

#ifdef __cplusplus
}
#endif

#endif
