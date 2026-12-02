#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

static void check_truncated_rights(int kind) {
    int sockets[2], kept[2], discarded[2];
    if (socketpair(AF_UNIX, kind, 0, sockets) ||
        pipe2(kept, O_NONBLOCK) || pipe2(discarded, O_NONBLOCK))
        _Exit(1);

    union {
        struct cmsghdr alignment;
        unsigned char bytes[CMSG_SPACE(2 * sizeof(int))];
    } control = {0};
    char byte = 'm';
    struct iovec vector = {&byte, sizeof byte};
    struct msghdr message = {
        .msg_iov = &vector, .msg_iovlen = 1,
        .msg_control = control.bytes, .msg_controllen = sizeof control.bytes
    };
    struct cmsghdr *header = CMSG_FIRSTHDR(&message);
    header->cmsg_len = CMSG_LEN(2 * sizeof(int));
    header->cmsg_level = SOL_SOCKET;
    header->cmsg_type = SCM_RIGHTS;
    int writers[] = {kept[1], discarded[1]};
    memcpy(CMSG_DATA(header), writers, sizeof writers);
    if (sendmsg(sockets[0], &message, 0) != 1 || close(kept[1]) || close(discarded[1]))
        _Exit(2);
    if (read(discarded[0], &byte, 1) != -1 || errno != EAGAIN) _Exit(3);

    byte = 0;
    memset(control.bytes, 0xa5, sizeof control.bytes);
    message.msg_controllen = CMSG_SPACE(sizeof(int));
    if (recvmsg(sockets[1], &message, MSG_CMSG_CLOEXEC) != 1 || byte != 'm' ||
        !(message.msg_flags & MSG_CTRUNC) || message.msg_controllen != CMSG_SPACE(sizeof(int)) ||
        control.bytes[CMSG_SPACE(sizeof(int))] != 0xa5)
        _Exit(4);
    header = CMSG_FIRSTHDR(&message);
    if (!header || header->cmsg_len != CMSG_LEN(sizeof(int)) ||
        header->cmsg_level != SOL_SOCKET || header->cmsg_type != SCM_RIGHTS ||
        CMSG_NXTHDR(&message, header))
        _Exit(5);
    int received;
    memcpy(&received, CMSG_DATA(header), sizeof received);
    if (fcntl(received, F_GETFD) != FD_CLOEXEC || write(received, "k", 1) != 1 ||
        read(kept[0], &byte, 1) != 1 || byte != 'k' || read(discarded[0], &byte, 1) != 0)
        _Exit(6);
    if (close(received) || read(kept[0], &byte, 1) != 0 ||
        close(kept[0]) || close(discarded[0]) || close(sockets[0]) || close(sockets[1]))
        _Exit(7);
}

static void check_unlinked_file_in_queue(void) {
    const char *path = "/tmp/rights-in-flight";
    int sockets[2];
    int original = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (original < 0 || socketpair(AF_UNIX, SOCK_STREAM, 0, sockets) ||
        write(original, "old", 3) != 3 || lseek(original, 1, SEEK_SET) != 1)
        _Exit(8);

    union {
        struct cmsghdr alignment;
        unsigned char bytes[CMSG_SPACE(sizeof(int))];
    } control = {0};
    char byte = 'f';
    struct iovec vector = {&byte, 1};
    struct msghdr message = {
        .msg_iov = &vector, .msg_iovlen = 1,
        .msg_control = control.bytes, .msg_controllen = sizeof control.bytes
    };
    struct cmsghdr *header = CMSG_FIRSTHDR(&message);
    header->cmsg_len = CMSG_LEN(sizeof(int));
    header->cmsg_level = SOL_SOCKET;
    header->cmsg_type = SCM_RIGHTS;
    memcpy(CMSG_DATA(header), &original, sizeof original);
    if (sendmsg(sockets[0], &message, 0) != 1 || close(original) || unlink(path))
        _Exit(9);
    int replacement = open(path, O_CREAT | O_EXCL | O_RDWR, 0600);
    if (replacement < 0 || write(replacement, "new", 3) != 3) _Exit(10);

    memset(control.bytes, 0, sizeof control.bytes);
    byte = 0;
    if (recvmsg(sockets[1], &message, 0) != 1 || byte != 'f' ||
        message.msg_flags & MSG_CTRUNC || message.msg_controllen != sizeof control.bytes ||
        header->cmsg_type != SCM_RIGHTS || header->cmsg_len != CMSG_LEN(sizeof(int)))
        _Exit(11);
    int received;
    memcpy(&received, CMSG_DATA(header), sizeof received);
    char data[3];
    if (read(received, data, 2) != 2 || memcmp(data, "ld", 2) ||
        pwrite(received, "!", 1, 0) != 1 || pread(replacement, data, 3, 0) != 3 ||
        memcmp(data, "new", 3) || close(received) || close(replacement) ||
        unlink(path) || close(sockets[0]) || close(sockets[1]))
        _Exit(12);
}

void _start(void) {
    check_unlinked_file_in_queue();
    check_truncated_rights(SOCK_STREAM);
    check_truncated_rights(SOCK_DGRAM);
    check_truncated_rights(SOCK_SEQPACKET);
    write(1, "socket-rights ok\n", 17);
    _Exit(0);
}
