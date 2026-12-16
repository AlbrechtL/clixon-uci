/*
 * Thin layer over libuci for the Rust crate "uci".
 *
 * It keeps libuci's structs and list macros on the C side, where they are
 * compiled against the uci.h of the libuci that runs, so the Rust side
 * never depends on a struct layout. Every function returns 0 or a UCI_ERR_*
 * code; cu_error() describes the last error.
 *
 * SPDX-License-Identifier: Apache-2.0
 */
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <uci.h>

enum cu_kind {
	CU_SECTION = 0,     /* a = name, b = type, anonymous */
	CU_OPTION = 1,      /* a = name, b = value */
	CU_LIST = 2,        /* a = name */
	CU_LIST_VALUE = 3,  /* b = value */
};

typedef void (*cu_visit_fn)(void *arg, int kind, const char *a, const char *b, int anonymous);

static char cu_errbuf[512];

const char *cu_error(struct uci_context *ctx)
{
	char *s = NULL;

	uci_get_errorstr(ctx, &s, NULL);
	snprintf(cu_errbuf, sizeof(cu_errbuf), "%s", s ? s : "unknown UCI error");
	free(s);
	return cu_errbuf;
}

/*
 * A context that reads and writes the files in confdir, and keeps its
 * deltas in savedir only. libuci's default delta directory (/tmp/.uci),
 * where LuCI and "uci set" stage changes, is removed from the search path:
 * otherwise loading would show those staged changes, and committing would
 * write them to the file too.
 */
struct uci_context *cu_open(const char *confdir, const char *savedir)
{
	struct uci_context *ctx = uci_alloc_context();
	struct uci_element *e, *tmp;

	if (!ctx)
		return NULL;
	if (uci_set_confdir(ctx, confdir) || uci_set_savedir(ctx, savedir)) {
		uci_free_context(ctx);
		return NULL;
	}
	uci_foreach_element_safe(&ctx->delta_path, tmp, e) {
		if (strcmp(e->name, savedir) != 0) {
			/* uci_list_del() is internal to libuci. */
			e->list.prev->next = e->list.next;
			e->list.next->prev = e->list.prev;
			free(e->name);
			free(e);
		}
	}
	return ctx;
}

void cu_close(struct uci_context *ctx)
{
	uci_free_context(ctx);
}

static void cu_unload(struct uci_context *ctx, const char *package)
{
	struct uci_ptr ptr = { .package = package };

	if (uci_lookup_ptr(ctx, &ptr, NULL, false) == UCI_OK && ptr.p)
		uci_unload(ctx, ptr.p);
}

/* Loads the package afresh and reports its sections and options. */
int cu_read(struct uci_context *ctx, const char *package, cu_visit_fn visit, void *arg)
{
	struct uci_package *p = NULL;
	struct uci_element *se, *oe, *le;
	int rc;

	cu_unload(ctx, package);
	rc = uci_load(ctx, package, &p);
	if (rc)
		return rc;
	uci_foreach_element(&p->sections, se) {
		struct uci_section *s = uci_to_section(se);

		visit(arg, CU_SECTION, se->name, s->type, s->anonymous);
		uci_foreach_element(&s->options, oe) {
			struct uci_option *o = uci_to_option(oe);

			if (o->type == UCI_TYPE_STRING) {
				visit(arg, CU_OPTION, oe->name, o->v.string, 0);
			} else {
				visit(arg, CU_LIST, oe->name, NULL, 0);
				uci_foreach_element(&o->v.list, le)
					visit(arg, CU_LIST_VALUE, NULL, le->name, 0);
			}
		}
	}
	uci_unload(ctx, p);
	return 0;
}

/* Starts a change: loads the package afresh, dropping unsaved changes. */
int cu_begin(struct uci_context *ctx, const char *package)
{
	struct uci_package *p = NULL;

	cu_unload(ctx, package);
	return uci_load(ctx, package, &p);
}

static int cu_lookup(struct uci_context *ctx, struct uci_ptr *ptr,
		     const char *package, const char *section, const char *option)
{
	memset(ptr, 0, sizeof(*ptr));
	ptr->package = package;
	ptr->section = section;
	ptr->option = option;
	return uci_lookup_ptr(ctx, ptr, NULL, false);
}

/* uci set package.section[.option]=value: creates or changes a section's
 * type when option is NULL, else sets an option. */
int cu_set(struct uci_context *ctx, const char *package, const char *section,
	   const char *option, const char *value)
{
	struct uci_ptr ptr;
	int rc = cu_lookup(ctx, &ptr, package, section, option);

	if (rc)
		return rc;
	ptr.value = value;
	return uci_set(ctx, &ptr);
}

int cu_add_list(struct uci_context *ctx, const char *package, const char *section,
		const char *option, const char *value)
{
	struct uci_ptr ptr;
	int rc = cu_lookup(ctx, &ptr, package, section, option);

	if (rc)
		return rc;
	ptr.value = value;
	return uci_add_list(ctx, &ptr);
}

/* uci delete package.section[.option]. Deleting what is not there is not an
 * error. */
int cu_delete(struct uci_context *ctx, const char *package, const char *section,
	      const char *option)
{
	struct uci_ptr ptr;
	int rc = cu_lookup(ctx, &ptr, package, section, option);

	if (rc)
		return rc;
	if (!(ptr.flags & UCI_LOOKUP_COMPLETE))
		return 0;
	return uci_delete(ctx, &ptr);
}

int cu_rename(struct uci_context *ctx, const char *package, const char *section,
	      const char *new_name)
{
	struct uci_ptr ptr;
	int rc = cu_lookup(ctx, &ptr, package, section, NULL);

	if (rc)
		return rc;
	if (!ptr.s)
		return UCI_ERR_NOTFOUND;
	ptr.value = new_name;
	return uci_rename(ctx, &ptr);
}

int cu_reorder(struct uci_context *ctx, const char *package, const char *section, int pos)
{
	struct uci_ptr ptr;
	int rc = cu_lookup(ctx, &ptr, package, section, NULL);

	if (rc)
		return rc;
	if (!ptr.s)
		return UCI_ERR_NOTFOUND;
	return uci_reorder_section(ctx, ptr.s, pos);
}

/* Writes the changes since cu_begin to the file. libuci merges them with
 * whatever else changed the file in the meantime, under its lock. */
int cu_commit(struct uci_context *ctx, const char *package)
{
	struct uci_ptr ptr;
	int rc = cu_lookup(ctx, &ptr, package, NULL, NULL);

	if (rc)
		return rc;
	rc = uci_commit(ctx, &ptr.p, false);
	cu_unload(ctx, package);
	return rc;
}

/* Drops the changes since cu_begin. */
void cu_abort(struct uci_context *ctx, const char *package)
{
	cu_unload(ctx, package);
}
