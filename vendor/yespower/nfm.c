#include <stdlib.h>
#include <string.h>
#include "yespower.h"
/* One reusable scratch region per mining thread. */
void *nfm_yespower_new(void) {
    yespower_local_t *local = malloc(sizeof *local);
    if (!local || yespower_init_local(local)) { free(local); return NULL; }
    return local;
}
int nfm_yespower_hash(void *local, const uint8_t *data, size_t len, uint32_t n, uint32_t r,
                      const uint8_t *pers, size_t perslen, uint8_t *out) {
    yespower_params_t p = {YESPOWER_1_0, n, r, pers, perslen};
    yespower_binary_t hash;
    if (yespower((yespower_local_t *)local, data, len, &p, &hash)) return -1;
    memcpy(out, hash.uc, 32);
    return 0;
}
void nfm_yespower_free(void *local) {
    if (local) { yespower_free_local((yespower_local_t *)local); free(local); }
}
