use super::{map_db_err, now_rfc3339, SqliteRepository};
use crate::domain::models::{BasketTemplateItemView, BasketTemplateView};
use crate::domain::normalizer::fold_turkish_ascii;
use crate::error::{AppError, ErrorCode};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{params, OptionalExtension};
use std::collections::{HashMap, HashSet};
use ulid::Ulid;

fn monotonic_next_timestamp(now: &str, previous: Option<&str>) -> String {
    let Some(prev) = previous else {
        return now.to_string();
    };
    if now > prev {
        return now.to_string();
    }
    DateTime::parse_from_rfc3339(prev)
        .map(|dt| {
            (dt.with_timezone(&Utc) + Duration::seconds(1))
                .to_rfc3339_opts(SecondsFormat::Secs, true)
        })
        .unwrap_or_else(|_| now.to_string())
}

impl SqliteRepository {
    pub(super) async fn list_basket_templates_impl(
        &self,
    ) -> Result<Vec<BasketTemplateView>, AppError> {
        self.run_blocking(|conn| {
            let mut tpl_stmt = conn
                .prepare(
                    "SELECT id, name, sort_order, created_at, updated_at
                     FROM basket_templates
                     ORDER BY sort_order ASC, created_at ASC",
                )
                .map_err(map_db_err)?;

            let tpl_rows = tpl_stmt
                .query_map([], |row| {
                    Ok(BasketTemplateView {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        sort_order: row.get(2)?,
                        created_at: row.get(3)?,
                        updated_at: row.get(4)?,
                        items: Vec::new(),
                    })
                })
                .map_err(map_db_err)?;

            let mut templates = Vec::new();
            for row in tpl_rows {
                templates.push(row.map_err(map_db_err)?);
            }
            if templates.is_empty() {
                return Ok(templates);
            }

            let mut item_stmt = conn
                .prepare(
                    "SELECT bti.id, bti.template_id, bti.product_key, p.title, p.brand,
                            bti.quantity, bti.note, bti.sort_order
                     FROM basket_template_items bti
                     JOIN products p ON p.product_key = bti.product_key
                     ORDER BY bti.template_id ASC, bti.sort_order ASC, bti.id ASC",
                )
                .map_err(map_db_err)?;

            let item_rows = item_stmt
                .query_map([], |row| {
                    Ok(BasketTemplateItemView {
                        id: row.get(0)?,
                        template_id: row.get(1)?,
                        product_key: row.get(2)?,
                        title: row.get(3)?,
                        brand: row.get(4)?,
                        quantity: row.get::<_, i64>(5)?.clamp(1, 99) as u32,
                        note: row.get(6)?,
                        sort_order: row.get(7)?,
                    })
                })
                .map_err(map_db_err)?;

            let mut items_by_tpl: HashMap<String, Vec<BasketTemplateItemView>> = HashMap::new();
            for row in item_rows {
                let item = row.map_err(map_db_err)?;
                items_by_tpl
                    .entry(item.template_id.clone())
                    .or_default()
                    .push(item);
            }

            for tpl in &mut templates {
                if let Some(items) = items_by_tpl.remove(&tpl.id) {
                    tpl.items = items;
                }
            }

            Ok(templates)
        })
        .await
    }

    pub(super) async fn save_basket_as_template_impl(
        &self,
        name: &str,
        product_keys: Option<&[String]>,
    ) -> Result<BasketTemplateView, AppError> {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            return Err(AppError::new(
                ErrorCode::OptPartialStock,
                "Şablon adı boş olamaz",
                false,
            )
            .with_source("sqlite"));
        }

        let selected_keys: Option<HashSet<String>> =
            product_keys.map(|keys| keys.iter().cloned().collect());

        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;

            let source_items: Vec<(String, String, Option<String>, i64, Option<String>)> =
                if matches!(selected_keys.as_ref(), Some(set) if set.is_empty()) {
                    Vec::new()
                } else {
                    let mut stmt = tx
                        .prepare(
                            "SELECT bi.product_key, p.title, p.brand, bi.quantity, bi.note
                             FROM basket_items bi
                             JOIN products p ON p.product_key = bi.product_key
                             ORDER BY bi.sort_order ASC, bi.created_at ASC",
                        )
                        .map_err(map_db_err)?;
                    let rows = stmt
                        .query_map([], |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, Option<String>>(2)?,
                                row.get::<_, i64>(3)?,
                                row.get::<_, Option<String>>(4)?,
                            ))
                        })
                        .map_err(map_db_err)?;
                    let mut collected = Vec::new();
                    for row in rows {
                        let entry = row.map_err(map_db_err)?;
                        if let Some(ref allow) = selected_keys {
                            if !allow.contains(&entry.0) {
                                continue;
                            }
                        }
                        collected.push(entry);
                    }
                    collected
                };

            if selected_keys.is_none() && source_items.is_empty() {
                return Err(AppError::new(
                    ErrorCode::OptPartialStock,
                    "Şablon kaydetmek için sepette en az bir ürün olmalı",
                    false,
                )
                .with_source("sqlite"));
            }

            let next_sort: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM basket_templates",
                    [],
                    |row| row.get(0),
                )
                .map_err(map_db_err)?;

            let now = now_rfc3339();
            let tpl_id = format!("tpl-{}", Ulid::new());

            tx.execute(
                "INSERT INTO basket_templates (id, name, sort_order, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![tpl_id, trimmed, next_sort, now],
            )
            .map_err(map_db_err)?;

            tx.execute(
                "DELETE FROM sync_tombstones WHERE entity_type = 'basket_template' AND entity_id = ?1",
                params![tpl_id],
            )
            .map_err(map_db_err)?;

            let mut item_views = Vec::with_capacity(source_items.len());
            for (idx, (product_key, title, brand, qty_raw, note)) in
                source_items.into_iter().enumerate()
            {
                let item_id = Ulid::new().to_string();
                let clamped_qty = qty_raw.clamp(1, 99);
                let sort_order = idx as i64;
                tx.execute(
                    "INSERT INTO basket_template_items (
                        id, template_id, product_key, quantity, note, sort_order
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![item_id, tpl_id, product_key, clamped_qty, note, sort_order],
                )
                .map_err(map_db_err)?;

                item_views.push(BasketTemplateItemView {
                    id: item_id,
                    template_id: tpl_id.clone(),
                    product_key,
                    title,
                    brand,
                    quantity: clamped_qty as u32,
                    note,
                    sort_order,
                });
            }

            tx.commit().map_err(map_db_err)?;

            Ok(BasketTemplateView {
                id: tpl_id,
                name: trimmed,
                sort_order: next_sort,
                created_at: now.clone(),
                updated_at: now,
                items: item_views,
            })
        })
        .await
    }

    pub(super) async fn apply_basket_template_impl(
        &self,
        template_id: &str,
        product_keys: Option<&[String]>,
    ) -> Result<usize, AppError> {
        let template_id = template_id.trim().to_string();
        let filter_keys: Option<HashSet<String>> = product_keys
            .filter(|keys| !keys.is_empty())
            .map(|keys| keys.iter().cloned().collect());

        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;

            let exists: Option<String> = tx
                .query_row(
                    "SELECT id FROM basket_templates WHERE id = ?1",
                    params![template_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_db_err)?;

            if exists.is_none() {
                return Err(AppError::new(
                    ErrorCode::OptPartialStock,
                    "Şablon bulunamadı",
                    false,
                )
                .with_source("sqlite"));
            }

            let items_to_apply: Vec<(String, u32, Option<String>, Option<String>)> = {
                let mut stmt = tx
                    .prepare(
                        "SELECT bti.product_key, bti.quantity, bti.note, p.title
                         FROM basket_template_items bti
                         LEFT JOIN products p ON p.product_key = bti.product_key
                         WHERE bti.template_id = ?1
                         ORDER BY bti.sort_order ASC, bti.id ASC",
                    )
                    .map_err(map_db_err)?;

                let rows = stmt
                    .query_map(params![template_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?.clamp(1, 99) as u32,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(3)?,
                        ))
                    })
                    .map_err(map_db_err)?;

                let mut collected = Vec::new();
                for row in rows {
                    let entry = row.map_err(map_db_err)?;
                    if let Some(ref allow) = filter_keys {
                        if !allow.contains(&entry.0) {
                            continue;
                        }
                    }
                    collected.push(entry);
                }
                collected
            };

            let mut next_sort: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM basket_items",
                    [],
                    |row| row.get(0),
                )
                .map_err(map_db_err)?;

            let now = now_rfc3339();
            let mut applied = 0usize;

            for (product_key, quantity, note_raw, product_title_opt) in items_to_apply {
                let Some(product_title) = product_title_opt else {
                    return Err(AppError::new(
                        ErrorCode::OptPartialStock,
                        "Secilen urun yerel katalogda bulunamadi",
                        false,
                    )
                    .with_source("sqlite"));
                };

                let clamped_qty = quantity.clamp(1, 99);
                let note = note_raw
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let id = Ulid::new().to_string();

                tx.execute(
                    "INSERT INTO basket_items (
                        id, product_key, quantity, note, is_checked, sort_order, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?6)
                    ON CONFLICT(product_key) DO UPDATE SET
                        quantity = MIN(99, basket_items.quantity + excluded.quantity),
                        note = COALESCE(excluded.note, basket_items.note),
                        is_checked = 0,
                        updated_at = excluded.updated_at",
                    params![id, product_key, i64::from(clamped_qty), note, next_sort, now],
                )
                .map_err(map_db_err)?;
                next_sort += 1;

                let normalized = fold_turkish_ascii(&product_title);
                if !normalized.is_empty() {
                    let _ = tx.execute(
                        "INSERT INTO top_queries (
                            normalized_query, display_label, canonical_product_key,
                            search_count, view_count, is_pinned, last_interacted_at
                        ) VALUES (?1, ?2, ?3, 0, 1, 0, ?4)
                        ON CONFLICT(normalized_query) DO UPDATE SET
                            display_label = excluded.display_label,
                            canonical_product_key = excluded.canonical_product_key,
                            view_count = top_queries.view_count + 1,
                            last_interacted_at = excluded.last_interacted_at",
                        params![normalized, product_title, product_key, now],
                    );
                }

                let persisted_id: String = tx
                    .query_row(
                        "SELECT id FROM basket_items WHERE product_key = ?1",
                        params![product_key],
                        |row| row.get(0),
                    )
                    .map_err(map_db_err)?;

                tx.execute(
                    "DELETE FROM sync_tombstones WHERE entity_type = 'basket_item' AND entity_id = ?1",
                    params![persisted_id],
                )
                .map_err(map_db_err)?;

                applied += 1;
            }

            tx.commit().map_err(map_db_err)?;
            Ok(applied)
        })
        .await
    }

    pub(super) async fn add_template_item_impl(
        &self,
        template_id: &str,
        product_key: &str,
        quantity: u32,
        note: Option<&str>,
    ) -> Result<BasketTemplateView, AppError> {
        let template_id = template_id.trim().to_string();
        let product_key = product_key.trim().to_string();
        let clamped_qty = quantity.clamp(1, 99);
        let note = note
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;

            let mut tpl: BasketTemplateView = tx
                .query_row(
                    "SELECT id, name, sort_order, created_at, updated_at
                     FROM basket_templates
                     WHERE id = ?1",
                    params![template_id],
                    |row| {
                        Ok(BasketTemplateView {
                            id: row.get(0)?,
                            name: row.get(1)?,
                            sort_order: row.get(2)?,
                            created_at: row.get(3)?,
                            updated_at: row.get(4)?,
                            items: Vec::new(),
                        })
                    },
                )
                .optional()
                .map_err(map_db_err)?
                .ok_or_else(|| {
                    AppError::new(ErrorCode::OptPartialStock, "Şablon bulunamadı", false)
                        .with_source("sqlite")
                })?;

            let product_exists: Option<String> = tx
                .query_row(
                    "SELECT product_key FROM products WHERE product_key = ?1",
                    params![product_key],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_db_err)?;

            if product_exists.is_none() {
                return Err(AppError::new(
                    ErrorCode::OptPartialStock,
                    "Seçilen ürün yerel katalogda bulunamadı",
                    false,
                )
                .with_source("sqlite"));
            }

            let next_sort: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(sort_order), -1) + 1
                     FROM basket_template_items
                     WHERE template_id = ?1",
                    params![template_id],
                    |row| row.get(0),
                )
                .map_err(map_db_err)?;

            let item_id = Ulid::new().to_string();
            tx.execute(
                "INSERT INTO basket_template_items (
                    id, template_id, product_key, quantity, note, sort_order
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(template_id, product_key) DO UPDATE SET
                    quantity = excluded.quantity,
                    note = COALESCE(excluded.note, basket_template_items.note)",
                params![
                    item_id,
                    template_id,
                    product_key,
                    i64::from(clamped_qty),
                    note,
                    next_sort
                ],
            )
            .map_err(map_db_err)?;

            let next_updated_at = monotonic_next_timestamp(&now_rfc3339(), Some(&tpl.updated_at));
            tx.execute(
                "UPDATE basket_templates SET updated_at = ?2 WHERE id = ?1",
                params![template_id, next_updated_at],
            )
            .map_err(map_db_err)?;
            tpl.updated_at = next_updated_at;

            let mut item_stmt = tx
                .prepare(
                    "SELECT bti.id, bti.template_id, bti.product_key, p.title, p.brand,
                            bti.quantity, bti.note, bti.sort_order
                     FROM basket_template_items bti
                     JOIN products p ON p.product_key = bti.product_key
                     WHERE bti.template_id = ?1
                     ORDER BY bti.sort_order ASC, bti.id ASC",
                )
                .map_err(map_db_err)?;
            let item_rows = item_stmt
                .query_map(params![template_id], |row| {
                    Ok(BasketTemplateItemView {
                        id: row.get(0)?,
                        template_id: row.get(1)?,
                        product_key: row.get(2)?,
                        title: row.get(3)?,
                        brand: row.get(4)?,
                        quantity: row.get::<_, i64>(5)?.clamp(1, 99) as u32,
                        note: row.get(6)?,
                        sort_order: row.get(7)?,
                    })
                })
                .map_err(map_db_err)?;
            for row in item_rows {
                tpl.items.push(row.map_err(map_db_err)?);
            }
            drop(item_stmt);

            tx.commit().map_err(map_db_err)?;
            Ok(tpl)
        })
        .await
    }

    pub(super) async fn remove_template_item_impl(
        &self,
        template_id: &str,
        product_key: &str,
    ) -> Result<(), AppError> {
        let template_id = template_id.trim().to_string();
        let product_key = product_key.trim().to_string();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            let prev_updated: Option<String> = tx
                .query_row(
                    "SELECT updated_at FROM basket_templates WHERE id = ?1",
                    params![template_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_db_err)?;
            tx.execute(
                "DELETE FROM basket_template_items
                 WHERE template_id = ?1 AND product_key = ?2",
                params![template_id, product_key],
            )
            .map_err(map_db_err)?;
            let next_updated = monotonic_next_timestamp(&now_rfc3339(), prev_updated.as_deref());
            tx.execute(
                "UPDATE basket_templates SET updated_at = ?2 WHERE id = ?1",
                params![template_id, next_updated],
            )
            .map_err(map_db_err)?;
            tx.commit().map_err(map_db_err)?;
            Ok(())
        })
        .await
    }

    pub(super) async fn delete_basket_template_impl(
        &self,
        template_id: &str,
    ) -> Result<(), AppError> {
        let template_id = template_id.trim().to_string();
        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;
            let prev_updated: Option<String> = tx
                .query_row(
                    "SELECT updated_at FROM basket_templates WHERE id = ?1",
                    params![template_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_db_err)?;
            let deleted = tx
                .execute(
                    "DELETE FROM basket_templates WHERE id = ?1",
                    params![template_id],
                )
                .map_err(map_db_err)?;
            if deleted > 0 {
                let now = now_rfc3339();
                let deleted_at = match prev_updated {
                    Some(prev) if prev > now => prev,
                    _ => now,
                };
                tx.execute(
                    "INSERT INTO sync_tombstones (entity_type, entity_id, deleted_at)
                     VALUES ('basket_template', ?1, ?2)
                     ON CONFLICT(entity_type, entity_id) DO UPDATE SET
                         deleted_at = MAX(sync_tombstones.deleted_at, excluded.deleted_at)",
                    params![template_id, deleted_at],
                )
                .map_err(map_db_err)?;
            }
            tx.commit().map_err(map_db_err)?;
            Ok(())
        })
        .await
    }
}
