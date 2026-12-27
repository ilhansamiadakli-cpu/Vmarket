use super::{map_db_err, now_rfc3339, SqliteRepository};
use crate::domain::models::{BasketTemplateItemView, BasketTemplateView};
use crate::error::{AppError, ErrorCode};
use rusqlite::{params, OptionalExtension};
use std::collections::{HashMap, HashSet};
use ulid::Ulid;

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

        self.run_blocking(move |conn| {
            let tx = conn.transaction().map_err(map_db_err)?;

            let source_items: Vec<(String, String, Option<String>, i64, Option<String>)> = {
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
                    collected.push(row.map_err(map_db_err)?);
                }
                collected
            };

            if source_items.is_empty() {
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

        let items_to_apply: Vec<(String, u32, Option<String>)> = self
            .run_blocking(move |conn| {
                let exists: Option<String> = conn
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

                let mut stmt = conn
                    .prepare(
                        "SELECT product_key, quantity, note
                         FROM basket_template_items
                         WHERE template_id = ?1
                         ORDER BY sort_order ASC, id ASC",
                    )
                    .map_err(map_db_err)?;

                let rows = stmt
                    .query_map(params![template_id], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?.clamp(1, 99) as u32,
                            row.get::<_, Option<String>>(2)?,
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
                Ok(collected)
            })
            .await?;

        let mut applied = 0usize;
        for (product_key, quantity, note) in items_to_apply {
            self.add_basket_item_impl(&product_key, quantity, note.as_deref())
                .await?;
            applied += 1;
        }
        Ok(applied)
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
            tx.execute(
                "DELETE FROM basket_template_items
                 WHERE template_id = ?1 AND product_key = ?2",
                params![template_id, product_key],
            )
            .map_err(map_db_err)?;
            tx.execute(
                "UPDATE basket_templates SET updated_at = ?2 WHERE id = ?1",
                params![template_id, now_rfc3339()],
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
            conn.execute(
                "DELETE FROM basket_templates WHERE id = ?1",
                params![template_id],
            )
            .map_err(map_db_err)?;
            Ok(())
        })
        .await
    }
}
