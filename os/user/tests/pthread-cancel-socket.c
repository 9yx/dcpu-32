#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/uio.h>
#include <sys/un.h>
#include <unistd.h>

#define LINE_TEXT_(line) #line
#define LINE_TEXT(line) LINE_TEXT_(line)
#define check(condition) do { \
    if (!(condition)) { \
        static const char message[] = "cancel socket failed at line " LINE_TEXT(__LINE__) "\n"; \
        write(1, message, sizeof(message) - 1); \
        _Exit(1); \
    } \
} while (0)

static const struct sockaddr_un address = { .sun_family = AF_UNIX, .sun_path = "/tmp/cancel-socket" };
static const struct sockaddr_un packet_address = { .sun_family = AF_UNIX, .sun_path = "/tmp/cancel-packet" };
static int listener, connector, io_socket, cleaned;
static char waitall_bytes[2];
enum operation {
    ACCEPT, CONNECT, RECV, RECV_WAITALL, RECVFROM, RECVMSG, SEND, SENDMSG, SENDTO,
    READ, READ_BUFFER, READV, WRITE, WRITE_BUFFER, WRITEV
};
static atomic_int entered, returned;

static void cleanup(void *arg) {
    (void)arg;
    ++cleaned;
}

enum invalid_operation {
    BAD_ACCEPT4, BAD_CONNECT, BAD_RECV, BAD_SENDTO, BAD_RECVFROM, BAD_SENDMSG,
    BAD_SEND, BAD_RECVMSG, BAD_ACCEPT
};

static ssize_t invalid_socket_call(enum invalid_operation operation) {
    char byte = 0;
    struct sockaddr_un source;
    socklen_t length = sizeof source;
    struct iovec vec = { .iov_base = &byte, .iov_len = 1 };
    struct msghdr message = { .msg_iov = &vec, .msg_iovlen = 1 };
    switch (operation) {
    case BAD_ACCEPT4:
        return accept4(listener, NULL, NULL, SOCK_STREAM);
    case BAD_CONNECT:
        return connect(listener, (const struct sockaddr *)&address, 1);
    case BAD_RECV:
        return recv(listener, &byte, 1, MSG_OOB);
    case BAD_SENDTO:
        return sendto(-1, &byte, 1, 0, (const struct sockaddr *)&packet_address, sizeof packet_address);
    case BAD_RECVFROM:
        return recvfrom(-1, &byte, 1, 0, (struct sockaddr *)&source, &length);
    case BAD_SENDMSG:
        message.msg_control = &byte;
        message.msg_controllen = 1;
        return sendmsg(listener, &message, 0);
    case BAD_SEND:
        return send(listener, &byte, 1, MSG_OOB);
    case BAD_RECVMSG:
        message.msg_iovlen = -1;
        return recvmsg(listener, &message, 0);
    case BAD_ACCEPT:
        return accept(-1, NULL, NULL);
    }
    return 0;
}

static void *pending_invalid_socket_call(void *arg) {
    enum invalid_operation operation = *(const enum invalid_operation *)arg;
    static const int errors[] = {
        EINVAL, EINVAL, EOPNOTSUPP, EBADF, EBADF, EINVAL, EOPNOTSUPP, EMSGSIZE, EBADF
    };
    pthread_cleanup_push(cleanup, NULL);
    check(pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL) == 0);
    check(pthread_cancel(pthread_self()) == 0);
    check(invalid_socket_call(operation) == -1 && errno == errors[operation]);
    check(pthread_setcancelstate(PTHREAD_CANCEL_ENABLE, NULL) == 0);
    invalid_socket_call(operation);
    pthread_setcancelstate(PTHREAD_CANCEL_DISABLE, NULL);
    check(0);
    pthread_cleanup_pop(0);
    return NULL;
}

static void *blocked_socket(void *arg) {
    char byte = 'Y';
    char buffer[32] = { 'Y' };
    struct iovec vec = { .iov_base = &byte, .iov_len = 1 };
    struct msghdr message = { .msg_iov = &vec, .msg_iovlen = 1 };
    struct sockaddr_un source;
    socklen_t length = sizeof source;
    pthread_cleanup_push(cleanup, NULL);
    atomic_store(&entered, 1);
    switch (*(const enum operation *)arg) {
    case ACCEPT: accept4(listener, NULL, NULL, SOCK_CLOEXEC); break;
    case CONNECT: connect(connector, (const struct sockaddr *)&address, sizeof address); break;
    case READ: read(io_socket, &byte, 1); break;
    case READ_BUFFER: read(io_socket, buffer, sizeof buffer); break;
    case READV: readv(io_socket, &vec, 1); break;
    case WRITE: write(io_socket, &byte, 1); break;
    case WRITE_BUFFER: write(io_socket, buffer, sizeof buffer); break;
    case WRITEV: writev(io_socket, &vec, 1); break;
    case RECV: recv(io_socket, &byte, 1, 0); break;
    case RECV_WAITALL: recv(io_socket, waitall_bytes, sizeof waitall_bytes, MSG_WAITALL); break;
    case RECVFROM: recvfrom(io_socket, &byte, 1, 0, (struct sockaddr *)&source, &length); break;
    case RECVMSG: recvmsg(io_socket, &message, 0); break;
    case SEND: send(io_socket, &byte, 1, 0); break;
    case SENDMSG: sendmsg(io_socket, &message, 0); break;
    case SENDTO: sendto(io_socket, &byte, 1, 0, (const struct sockaddr *)&packet_address, sizeof packet_address); break;
    }
    atomic_store(&returned, 1);
    pthread_cleanup_pop(0);
    return NULL;
}

static void cancel_waiter(const pthread_attr_t *attr, enum operation operation) {
    pthread_t waiter;
    atomic_store(&entered, 0);
    atomic_store(&returned, 0);
    check(pthread_create(&waiter, attr, blocked_socket, &operation) == 0);
    check(atomic_load(&entered) && !atomic_load(&returned));
    check(pthread_cancel(waiter) == 0);
    void *result;
    check(pthread_join(waiter, &result) == 0 && result == PTHREAD_CANCELED);
    check(!atomic_load(&returned));
}

static void *echo_descriptor(void *arg) {
    int fd = *(const int *)arg;
    char bytes[2];
    struct iovec vectors[] = {
        { .iov_base = &bytes[0], .iov_len = 1 },
        { .iov_base = &bytes[1], .iov_len = 1 },
    };
    return readv(fd, vectors, 2) == 2 && writev(fd, vectors, 2) == 2 ? arg : NULL;
}

static int listener_name_matches(int fd, int peer) {
    struct sockaddr_un named;
    socklen_t length = sizeof named;
    int status = peer
        ? getpeername(fd, (struct sockaddr *)&named, &length)
        : getsockname(fd, (struct sockaddr *)&named, &length);
    size_t name_bytes = strlen(address.sun_path) + 1;
    return status == 0 && named.sun_family == AF_UNIX
        && length == sizeof(named.sun_family) + name_bytes
        && memcmp(named.sun_path, address.sun_path, name_bytes) == 0;
}

static void *listen_from_worker(void *arg) {
    int fd = *(const int *)arg;
    if (listen(fd, 1) != 0 || !listener_name_matches(fd, 0))
        return NULL;

    int pair[2];
    if (socketpair(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0, pair) != 0)
        return NULL;
    struct sockaddr unspecified = { .sa_family = AF_UNSPEC };
    struct sockaddr_un peer;
    socklen_t length = sizeof peer;
    int valid = fcntl(pair[0], F_GETFD) == FD_CLOEXEC
        && fcntl(pair[1], F_GETFD) == FD_CLOEXEC
        && connect(pair[0], &unspecified, sizeof unspecified) == 0
        && getpeername(pair[0], (struct sockaddr *)&peer, &length) == -1 && errno == ENOTCONN;
    int first_closed = close(pair[0]) == 0;
    int second_closed = close(pair[1]) == 0;
    return valid && first_closed && second_closed ? arg : NULL;
}

static void *wait_for_eof(void *arg) {
    int fd = *(const int *)arg;
    char byte;
    atomic_store(&entered, 1);
    ssize_t count = read(fd, &byte, 1);
    atomic_store(&returned, 1);
    return count == 0 ? arg : NULL;
}

static void *shutdown_from_worker(void *arg) {
    int fd = *(const int *)arg;
    return listener_name_matches(fd, 1) && shutdown(fd, SHUT_WR) == 0 ? arg : NULL;
}

static void *accept_ready(void *arg) {
    int *fd = arg;
    atomic_store(&entered, 1);
    *fd = accept4(listener, NULL, NULL, SOCK_CLOEXEC);
    return *fd >= 0 ? arg : NULL;
}

static void *read_datagram(void *arg) {
    int fd = *(const int *)arg;
    char byte;
    atomic_store(&entered, 1);
    return recv(fd, &byte, 1, 0) == 1 && byte == 'D' ? arg : NULL;
}

static void *send_datagram(void *arg) {
    int fd = *(const int *)arg;
    atomic_store(&entered, 1);
    return sendto(fd, "Z", 1, 0, (const struct sockaddr *)&packet_address, sizeof packet_address) == 1 ? arg : NULL;
}

void _start(void) {
    listener = socket(AF_UNIX, SOCK_STREAM, 0);
    check(listener >= 0);
    check(bind(listener, (const struct sockaddr *)&address, sizeof address) == 0);

    struct sched_param priority = { .sched_priority = 1 };
    check(sched_setscheduler(0, SCHED_FIFO, &priority) == SCHED_OTHER);
    pthread_attr_t attr;
    check(pthread_attr_init(&attr) == 0);
    check(pthread_attr_setinheritsched(&attr, PTHREAD_EXPLICIT_SCHED) == 0);
    check(pthread_attr_setschedpolicy(&attr, SCHED_SPORADIC) == 0);
    struct sched_param sporadic = {
        .sched_priority = 9,
        .sched_ss_low_priority = 2,
        .sched_ss_repl_period = { .tv_nsec = 20000000 },
        .sched_ss_init_budget = { .tv_nsec = 2000000 },
        .sched_ss_max_repl = 4,
    };
    check(pthread_attr_setschedparam(&attr, &sporadic) == 0);

    pthread_t control_worker;
    void *result;
    check(pthread_create(&control_worker, &attr, listen_from_worker, &listener) == 0);
    check(pthread_join(control_worker, &result) == 0 && result == &listener);

    cancel_waiter(&attr, ACCEPT);
    check(cleaned == 1);
    pthread_t waiting_accept;
    int accepted_later = -1;
    atomic_store(&entered, 0);
    check(pthread_create(&waiting_accept, &attr, accept_ready, &accepted_later) == 0);
    check(atomic_load(&entered) && accepted_later == -1);
    int later = socket(AF_UNIX, SOCK_STREAM, 0);
    check(later >= 0 && connect(later, (const struct sockaddr *)&address, sizeof address) == 0);
    check(pthread_join(waiting_accept, &result) == 0 && result == &accepted_later);
    check(fcntl(accepted_later, F_GETFD) == FD_CLOEXEC);
    check(close(accepted_later) == 0 && close(later) == 0);
    int first = socket(AF_UNIX, SOCK_STREAM, 0);
    check(first >= 0 && connect(first, (const struct sockaddr *)&address, sizeof address) == 0);
    connector = socket(AF_UNIX, SOCK_STREAM, 0);
    check(connector >= 0);
    cancel_waiter(&attr, CONNECT);
    check(cleaned == 2);
    check(connect(connector, (const struct sockaddr *)&address, sizeof address) == -1 && errno == EALREADY);

    int accepted = accept4(listener, NULL, NULL, SOCK_CLOEXEC);
    check(accepted >= 0 && fcntl(accepted, F_GETFD) == FD_CLOEXEC);
    check(close(accepted) == 0 && close(first) == 0);
    accepted = accept(listener, NULL, NULL);
    check(accepted >= 0 && send(connector, "X", 1, 0) == 1);
    char byte;
    check(recv(accepted, &byte, 1, 0) == 1 && byte == 'X');
    io_socket = accepted;
    cancel_waiter(&attr, RECV);
    cancel_waiter(&attr, RECVMSG);
    cancel_waiter(&attr, READ);
    cancel_waiter(&attr, READ_BUFFER);
    cancel_waiter(&attr, READV);
    struct timeval timeout = { .tv_sec = 10 };
    check(setsockopt(accepted, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof timeout) == 0);
    check(send(connector, "P", 1, 0) == 1);
    cancel_waiter(&attr, RECV_WAITALL);
    check(waitall_bytes[0] == 'P');
    check(recv(accepted, &byte, 1, MSG_DONTWAIT) == -1 && errno == EAGAIN);
    check(send(connector, "R", 1, 0) == 1);
    check(recv(accepted, &byte, 1, 0) == 1 && byte == 'R');

    io_socket = connector;
    unsigned filled = 0;
    char buffer[256];
    for (unsigned i = 0; i < sizeof buffer; ++i)
        buffer[i] = 'F';
    ssize_t count;
    while ((count = send(connector, buffer, sizeof buffer, MSG_DONTWAIT)) > 0) {
        filled += count;
        check(filled < 65536);
    }
    while (send(connector, "F", 1, MSG_DONTWAIT) == 1)
        check(++filled < 65536);
    check(filled != 0 && errno == EAGAIN);
    cancel_waiter(&attr, SEND);
    cancel_waiter(&attr, SENDMSG);
    cancel_waiter(&attr, WRITE);
    cancel_waiter(&attr, WRITE_BUFFER);
    cancel_waiter(&attr, WRITEV);
    while (filled != 0) {
        count = recv(accepted, buffer, sizeof buffer, 0);
        check(count > 0 && count <= filled);
        for (ssize_t i = 0; i < count; ++i)
            check(buffer[i] == 'F');
        filled -= count;
    }
    check(recv(accepted, &byte, 1, MSG_DONTWAIT) == -1 && errno == EAGAIN);

    pthread_t echo;
    char echoed[2];
    check(write(connector, "OK", 2) == 2);
    check(pthread_create(&echo, &attr, echo_descriptor, &accepted) == 0);
    check(pthread_join(echo, &result) == 0 && result == &accepted);
    check(read(connector, echoed, sizeof echoed) == 2 && echoed[0] == 'O' && echoed[1] == 'K');

    pthread_t reader;
    atomic_store(&entered, 0);
    atomic_store(&returned, 0);
    check(pthread_create(&reader, &attr, wait_for_eof, &accepted) == 0);
    check(atomic_load(&entered) && !atomic_load(&returned));
    check(pthread_create(&control_worker, &attr, shutdown_from_worker, &connector) == 0);
    check(pthread_join(control_worker, &result) == 0 && result == &connector);
    check(pthread_join(reader, &result) == 0 && result == &accepted);
    check(write(accepted, "S", 1) == 1);
    check(read(connector, &byte, 1) == 1 && byte == 'S');

    int datagram[2];
    check(socketpair(AF_UNIX, SOCK_DGRAM, 0, datagram) == 0);
    io_socket = datagram[0];
    cancel_waiter(&attr, RECVFROM);
    atomic_store(&entered, 0);
    check(pthread_create(&reader, &attr, read_datagram, &datagram[0]) == 0);
    check(atomic_load(&entered));
    check(send(datagram[1], "D", 1, 0) == 1);
    check(pthread_join(reader, &result) == 0 && result == &datagram[0]);
    check(close(datagram[0]) == 0 && close(datagram[1]) == 0);
    int receiver = socket(AF_UNIX, SOCK_DGRAM, 0);
    io_socket = socket(AF_UNIX, SOCK_DGRAM, 0);
    check(receiver >= 0 && io_socket >= 0);
    check(bind(receiver, (const struct sockaddr *)&packet_address, sizeof packet_address) == 0);
    filled = 0;
    while (sendto(io_socket, "F", 1, MSG_DONTWAIT,
                  (const struct sockaddr *)&packet_address, sizeof packet_address) == 1)
        check(++filled < 256);
    check(filled != 0 && errno == EAGAIN);
    cancel_waiter(&attr, SENDTO);
    pthread_t waiting_sender;
    atomic_store(&entered, 0);
    check(pthread_create(&waiting_sender, &attr, send_datagram, &io_socket) == 0);
    check(atomic_load(&entered));
    check(recv(receiver, &byte, 1, 0) == 1 && byte == 'F');
    check(pthread_join(waiting_sender, &result) == 0 && result == &io_socket);
    for (unsigned left = filled - 1; left != 0; --left)
        check(recv(receiver, &byte, 1, 0) == 1 && byte == 'F');
    check(recv(receiver, &byte, 1, 0) == 1 && byte == 'Z');
    check(recv(receiver, &byte, 1, MSG_DONTWAIT) == -1 && errno == EAGAIN);
    check(close(receiver) == 0 && close(io_socket) == 0 && unlink(packet_address.sun_path) == 0);
    check(cleaned == 15);
    for (enum invalid_operation operation = BAD_ACCEPT4; operation <= BAD_ACCEPT; ++operation) {
        pthread_t blocked;
        check(pthread_create(&blocked, NULL, pending_invalid_socket_call, &operation) == 0);
        check(pthread_join(blocked, &result) == 0 && result == PTHREAD_CANCELED);
        check(cleaned == 16 + operation);
    }
    check(close(accepted) == 0 && close(connector) == 0 && close(listener) == 0);
    check(unlink(address.sun_path) == 0 && pthread_attr_destroy(&attr) == 0);
    static const char ok[] = "pthread-cancel-socket ok\n";
    check(write(1, ok, sizeof(ok) - 1) == sizeof(ok) - 1);
    _Exit(0);
}
