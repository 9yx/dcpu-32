#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void check(int ok) { if (!ok) _Exit(99); }

static void unpack(char bits[64], const unsigned char bytes[8]) {
    for (unsigned index = 0; index < 64; ++index)
        bits[index] = (bytes[index / 8] >> (7 - index % 8)) & 1;
}

void _start(void) {
    static const unsigned char key_bytes[8] = {0x13, 0x34, 0x57, 0x79, 0x9b, 0xbc, 0xdf, 0xf1};
    static const unsigned char plain_bytes[8] = {0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef};
    static const unsigned char cipher_bytes[8] = {0x85, 0xe8, 0x13, 0x54, 0x0f, 0x0a, 0xb4, 0x05};
    char key[64], plain[64], cipher[64], block[64];

    check(sysconf(_SC_XOPEN_CRYPT) == _XOPEN_CRYPT);
    unpack(key, key_bytes);
    unpack(plain, plain_bytes);
    unpack(cipher, cipher_bytes);
    memcpy(block, plain, sizeof block);
    errno = EBUSY;
    setkey(key);
    check(errno == EBUSY);

    char *hash = crypt("password", "ab");
    check(hash != NULL && !strcmp(hash, "abJnggxhB/yWI") && errno == EBUSY);
    check(crypt("password", hash) == hash && !strcmp(hash, "abJnggxhB/yWI"));
    check(crypt("abcdefgh!more", "zZ") == hash && !strcmp(hash, "zZx8AiUhD/THE"));

    errno = EBUSY;
    encrypt(block, 0);
    check(errno == EBUSY && !memcmp(block, cipher, sizeof block));
    encrypt(block, 1);
    check(errno == EBUSY && !memcmp(block, plain, sizeof block));

    key[0] = 2;
    setkey(key);
    check(errno == EINVAL);
    encrypt(block, 0);
    check(!memcmp(block, cipher, sizeof block));
    errno = 0;
    encrypt(block, 2);
    check(errno == EINVAL && !memcmp(block, cipher, sizeof block));
    block[2] = 2;
    errno = 0;
    encrypt(block, 1);
    check(errno == EINVAL && block[2] == 2);

    errno = 0;
    check(crypt("password", "a") == NULL && errno == EINVAL);
    check(!strcmp(hash, "zZx8AiUhD/THE"));
    check(crypt("password", "$x") == NULL && errno == EINVAL);

    write(1, "legacy-crypt ok\n", 16);
    _Exit(0);
}
