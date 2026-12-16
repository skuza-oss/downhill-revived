/* Windows host only. The native picture's original pad timestamp joins the
   EE and renderer events without changing the common GS or web ABI. */
#ifndef DHD_REFLEX_H
#define DHD_REFLEX_H
int dhd_reflex_active(void);
int dhd_reflex_begin(void);
void dhd_reflex_end(double began, const float *rotation, const float *projection);
void dhd_reflex_submit(double began);
void dhd_reflex_submitted(void);
void dhd_reflex_present(int start);
void dhd_ngx_shutdown(void);
#endif
