#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int main(int argc, char **argv) {
    long n = atol(argv[2]);
    if (strcmp(argv[1], "sum") == 0) {
        long long s = 0; for (long i = 0; i < n; i++) s += i;
        if (s != 499999500000LL) return 1; printf("%lld\n", s);
    } else if (strcmp(argv[1], "sq") == 0) {
        long long s = 0; for (long i = 0; i < n; i++) s += i * i;
        if (s != 333332833333500000LL) return 1; printf("%lld\n", s);
    } else if (strcmp(argv[1], "list_sq") == 0) {
        long long *a = malloc(sizeof(long long) * n);
        for (long i = 0; i < n; i++) a[i] = i;
        long long s = 0; for (long i = 0; i < n; i++) s += a[i] * a[i];
        if (s != 333332833333500000LL) return 1; printf("%lld\n", s); free(a);
    } else if (strcmp(argv[1], "chain") == 0) {
        long *out = malloc(sizeof(long) * n); long m = 0;
        for (long i = 0; i < n; i++) if (i % 3 == 0) out[m++] = i * 2 + 1;
        if (m != 66667) return 1; printf("%ld\n", m); free(out);
    }
    return 0;
}
