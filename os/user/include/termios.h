#ifndef _DCPU32_TERMIOS_H
#define _DCPU32_TERMIOS_H

#include <sys/types.h>

typedef unsigned int tcflag_t;
typedef unsigned char cc_t;
typedef unsigned int speed_t;

#define B0 0U
#define B50 1U
#define B75 2U
#define B110 3U
#define B134 4U
#define B150 5U
#define B200 6U
#define B300 7U
#define B600 8U
#define B1200 9U
#define B1800 10U
#define B2400 11U
#define B4800 12U
#define B9600 13U
#define B19200 14U
#define B38400 15U
#define B57600 16U
#define B115200 17U
#define B230400 18U

#define ICRNL 1U
#define IGNCR 2U
#define INLCR 4U
#define ISTRIP 8U
#define IXON 16U
#define IXANY 32U
#define IXOFF 64U
#define INPCK 128U

#define OPOST 1U
#define ONLCR 2U
#define OCRNL 4U
#define ONOCR 8U
#define ONLRET 16U

#define ICANON 1U
#define ECHO 2U
#define ECHOE 4U
#define ISIG 8U
#define NOFLSH 16U
#define TOSTOP 64U
#define ECHOK 128U
#define ECHONL 256U
#define IEXTEN 512U
#define ECHOCTL 1024U

#define TCSANOW 0
#define TCSADRAIN 1
#define TCSAFLUSH 2

#define TCIFLUSH 0
#define TCOFLUSH 1
#define TCIOFLUSH 2

#define TCOOFF 0
#define TCOON 1
#define TCIOFF 2
#define TCION 3

#define VEOF 0
#define VERASE 1
#define VKILL 2
#define VEOL 3
#define VMIN 4
#define VTIME 5
#define VINTR 6
#define VSUSP 7
#define VQUIT 8
#define VSTART 9
#define VSTOP 10
#define VWERASE 11
#define VLNEXT 12
#define NCCS 13

struct termios {
    tcflag_t c_iflag;
    tcflag_t c_oflag;
    tcflag_t c_cflag;
    tcflag_t c_lflag;
    cc_t c_cc[NCCS];
};

struct winsize {
    unsigned short ws_row;
    unsigned short ws_col;
};

#ifdef __cplusplus
extern "C" {
#endif
speed_t cfgetispeed(const struct termios *attrs);
speed_t cfgetospeed(const struct termios *attrs);
int cfsetispeed(struct termios *attrs, speed_t speed);
int cfsetospeed(struct termios *attrs, speed_t speed);
int cfsetspeed(struct termios *attrs, speed_t speed);
int tcgetattr(int fd, struct termios *attrs);
int tcsetattr(int fd, int action, const struct termios *attrs);
int tcflush(int fd, int queue_selector);
int tcdrain(int fd);
int tcsendbreak(int fd, int duration);
int tcflow(int fd, int action);
pid_t tcgetsid(int fd);
int tcgetwinsize(int fd, struct winsize *size);
int tcsetwinsize(int fd, const struct winsize *size);
#ifdef __cplusplus
}
#endif
#endif
