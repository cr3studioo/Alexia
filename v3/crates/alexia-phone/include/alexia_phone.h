/* SPDX-License-Identifier: AGPL-3.0-only */
/* alexia-phone's C ABI (v3/crates/alexia-phone/src/ffi.rs). Every string is UTF-8 JSON. */
#ifndef ALEXIA_PHONE_H
#define ALEXIA_PHONE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct AlexiaPhone AlexiaPhone;
/* config_json: {"dir","name","appVersion"}. NULL on failure, with *error_out a sentence the caller frees. */
AlexiaPhone *alexia_phone_start(const char *config_json, char **error_out);
/* request_json → {"ok":<value>} or {"error":"<sentence>"}. Blocks; never call on the main thread. */
char *alexia_phone_call(AlexiaPhone *phone, const char *request_json);
/* The next PhoneDown line, or {"t":"closed"}, or NULL when nothing came within wait_ms. Blocks. */
char *alexia_phone_next(AlexiaPhone *phone, uint32_t wait_ms);
void alexia_phone_free_string(char *s);
void alexia_phone_stop(AlexiaPhone *phone);

#ifdef __cplusplus
}
#endif

#endif
