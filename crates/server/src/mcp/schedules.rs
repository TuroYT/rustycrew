//! The tools about schedules.

use super::{
    Ctx, ToolError, ToolResult,
    args::Args,
    rules,
    threads::{child_config, parse_mode, steerable},
};
use crate::util::internal;
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use rustycrew_proto::*;
use rustycrew_store::ScheduleMaker;
use serde_json::{Value, json};

pub async fn create(ctx: &Ctx, args: &Args) -> ToolResult {
    let app = &ctx.app;
    let name = args.required_text("name")?;
    let prompt = args.required_text_of(&["prompt", "task"])?;
    let recurrence = recurrence(args)?;
    let target = match args.text("thread_id")? {
        Some(id) => {
            let id = ThreadId::new(id);
            // This thread may be sent messages again and again by its own schedule.
            if id != ctx.me.id {
                steerable(app, ctx, &id).await?;
            }
            ScheduleTarget::Thread { thread_id: id }
        }
        None => {
            let all = app.store.threads(false).await.map_err(internal)?;
            rules::may_have_children(&ctx.me, &all)?;
            let config = child_config(&ctx.me.config, args)?;
            // Better said now than at the first run.
            app.engine.check_plan(app, &config).await?;
            ScheduleTarget::NewThread {
                project_id: args
                    .text("project_id")?
                    .map_or_else(|| ctx.me.project_id.clone(), ProjectId::new),
                config,
                workspace: match args.flag("worktree")?.unwrap_or(false) {
                    true => WorkspaceKind::Worktree,
                    false => WorkspaceKind::Local,
                },
            }
        }
    };
    if let Some(mode) = args.text("mode")? {
        rules::mode_for(ctx.me.config.mode, Some(parse_mode(&mode)?))?;
    }
    let spec = ScheduleSpec {
        name,
        prompt,
        recurrence,
        target,
        enabled: args.flag("enabled")?.unwrap_or(true),
        time_zone: None,
    };
    let maker = ScheduleMaker {
        thread_id: ctx.me.id.clone(),
        mode: ctx.me.config.mode,
        plan: ctx.me.config.plan,
    };
    let saved = crate::scheduler::save_for_agent(app, maker, spec).await?;
    Ok(describe(&saved))
}

pub async fn list(ctx: &Ctx) -> ToolResult {
    let all = ctx.app.store.schedules().await.map_err(internal)?;
    let schedules: Vec<Value> = all.iter().map(describe).collect();
    Ok(json!({ "schedules": schedules }))
}

pub async fn delete(ctx: &Ctx, args: &Args) -> ToolResult {
    let id = ScheduleId::new(args.required_text("schedule_id")?);
    let store = &ctx.app.store;
    let all = store.schedules().await.map_err(internal)?;
    if !all.iter().any(|schedule| schedule.id == id) {
        return Err(ToolError::new("This schedule does not exist."));
    }
    let maker = store.schedule_maker(&id).await.map_err(internal)?;
    let own = match maker.map(|maker| maker.thread_id) {
        Some(thread) if thread == ctx.me.id => true,
        Some(thread) => {
            let made_by = store.thread(&thread).await.map_err(internal)?;
            made_by.is_some_and(|thread| rules::is_child_of(&thread, &ctx.me.id))
        }
        None => false,
    };
    if !own {
        return Err(ToolError::new(
            "You can only delete the schedules that you or the threads you started made. Ask the user to delete this one.",
        ));
    }
    crate::scheduler::delete(&ctx.app, &id).await?;
    Ok(json!({ "schedule_id": id, "deleted": true }))
}

fn describe(schedule: &Schedule) -> Value {
    let zone = TimeZone::system();
    let local = |ms: Millis| {
        Timestamp::from_millisecond(ms).ok().map(|at| {
            let local = zone.to_datetime(at);
            format!("{} {:02}:{:02}", local.date(), local.hour(), local.minute())
        })
    };
    json!({
        "schedule_id": schedule.id,
        "name": schedule.spec.name,
        "enabled": schedule.spec.enabled,
        "recurrence": schedule.spec.recurrence,
        "target": schedule.spec.target,
        "next_run_at": schedule.next_run_at,
        "next_run": schedule.next_run_at.and_then(local),
        "last_run_at": schedule.last_run_at,
        "last_thread_id": schedule.last_thread_id,
        "last_error": schedule.last_error,
    })
}

/// `recurrence` as an object (or a string holding one), or `every_minutes` alone.
fn recurrence(args: &Args) -> Result<Recurrence, ToolError> {
    let Some(fields) = args.object("recurrence")? else {
        let minutes = args.uint("every_minutes")?.ok_or_else(|| {
            ToolError::new(
                "Say when it runs: “recurrence” (type every, daily or once) or “every_minutes”.",
            )
        })?;
        return every(minutes);
    };
    let fields = Args::from_map(fields);
    match fields.required_text("type")?.as_str() {
        "every" => every(
            fields
                .uint("minutes")?
                .ok_or_else(|| ToolError::new("“every” needs “minutes”."))?,
        ),
        "daily" => {
            let hour = fields
                .uint("hour")?
                .ok_or_else(|| ToolError::new("“daily” needs “hour” (0 to 23)."))?;
            let minute = fields.uint("minute")?.unwrap_or(0);
            let weekdays = fields.numbers("weekdays")?.unwrap_or_default();
            let weekdays = weekdays
                .into_iter()
                .map(|day| u8::try_from(day).ok().filter(|day| *day <= 6))
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(|| {
                    ToolError::new("“weekdays” holds numbers from 0 (Monday) to 6 (Sunday).")
                })?;
            let small = |value: u64, what: &str| {
                u8::try_from(value)
                    .map_err(|_| ToolError::new(format!("“{what}” is out of range.")))
            };
            Ok(Recurrence::Daily {
                hour: small(hour, "hour")?,
                minute: small(minute, "minute")?,
                weekdays,
            })
        }
        "once" => once(&fields),
        other => Err(ToolError::new(format!(
            "“type” is every, daily or once, not “{other}”."
        ))),
    }
}

fn every(minutes: u64) -> Result<Recurrence, ToolError> {
    let minutes = u32::try_from(minutes).map_err(|_| ToolError::new("“minutes” is too large."))?;
    Ok(Recurrence::Every { minutes })
}

/// `at` is milliseconds since 1970, a time with a zone (`2026-12-25T09:00:00+01:00`) or a
/// local time without one (`2026-12-25 09:00`). `in_minutes` counts from now.
fn once(fields: &Args) -> Result<Recurrence, ToolError> {
    if let Some(minutes) = fields.uint("in_minutes")? {
        let minutes =
            i64::try_from(minutes).map_err(|_| ToolError::new("“in_minutes” is too large."))?;
        return Ok(Recurrence::Once {
            at: crate::util::now().saturating_add(minutes.saturating_mul(60_000)),
        });
    }
    if let Some(ms) = fields.int("at").ok().flatten() {
        return Ok(Recurrence::Once { at: ms });
    }
    let text = fields
        .text("at")?
        .ok_or_else(|| ToolError::new("“once” needs “at” or “in_minutes”."))?;
    parse_time(&text, &TimeZone::system()).map(|at| Recurrence::Once { at })
}

pub fn parse_time(text: &str, zone: &TimeZone) -> Result<Millis, ToolError> {
    let not = || {
        ToolError::new(format!(
            "“{text}” is not a time. Write it like 2026-12-25T09:00:00+01:00 or 2026-12-25 09:00."
        ))
    };
    if let Ok(at) = text.parse::<Timestamp>() {
        return Ok(at.as_millisecond());
    }
    let local = text.replace(' ', "T");
    let civil = local
        .parse::<DateTime>()
        .or_else(|_| format!("{local}:00").parse::<DateTime>());
    // A time inside a spring gap lands just after it, one that happens twice is the first.
    let at = zone
        .to_ambiguous_timestamp(civil.map_err(|_| not())?)
        .compatible()
        .map_err(|_| not())?;
    Ok(at.as_millisecond())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paris() -> TimeZone {
        TimeZone::get("Europe/Paris").unwrap()
    }

    #[test]
    fn times_are_read_with_or_without_a_zone() {
        let utc = parse_time("2026-12-25T09:00:00Z", &paris()).unwrap();
        assert_eq!(utc, 1_798_189_200_000);
        // Paris is one hour ahead of UTC in December.
        assert_eq!(
            parse_time("2026-12-25T10:00:00+01:00", &paris()).unwrap(),
            utc
        );
        assert_eq!(parse_time("2026-12-25 10:00", &paris()).unwrap(), utc);
        assert_eq!(parse_time("2026-12-25T10:00", &paris()).unwrap(), utc);
        assert_eq!(parse_time("2026-12-25T10:00:00", &paris()).unwrap(), utc);
        for bad in ["", "tomorrow", "2026-13-01 10:00", "25/12/2026"] {
            assert!(parse_time(bad, &paris()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_time_inside_a_spring_gap_lands_after_it() {
        // 02:30 does not exist in Paris on 2027-03-28: clocks jump from 02:00 to 03:00.
        let at = parse_time("2027-03-28 02:30", &paris()).unwrap();
        let shown = paris().to_datetime(Timestamp::from_millisecond(at).unwrap());
        assert_eq!((shown.hour(), shown.minute()), (3, 30));
    }

    fn args(value: Value) -> Args {
        Args::parse(Some(&value)).unwrap()
    }

    #[test]
    fn recurrences_accept_what_agents_send() {
        assert_eq!(
            recurrence(&args(json!({"every_minutes": "15"}))).unwrap(),
            Recurrence::Every { minutes: 15 }
        );
        assert_eq!(
            recurrence(&args(
                json!({"recurrence": r#"{"type":"every","minutes":"5"}"#})
            ))
            .unwrap(),
            Recurrence::Every { minutes: 5 }
        );
        assert_eq!(
            recurrence(&args(
                json!({"recurrence": {"type":"daily","hour":"9","weekdays":"[0,4]"}})
            ))
            .unwrap(),
            Recurrence::Daily {
                hour: 9,
                minute: 0,
                weekdays: vec![0, 4]
            }
        );
        assert_eq!(
            recurrence(&args(
                json!({"recurrence": {"type":"once","at":1798189200000_i64}})
            ))
            .unwrap(),
            Recurrence::Once {
                at: 1_798_189_200_000
            }
        );
        let soon = recurrence(&args(
            json!({"recurrence": {"type":"once","in_minutes":10}}),
        ))
        .unwrap();
        let Recurrence::Once { at } = soon else {
            panic!("{soon:?}")
        };
        assert!((at - crate::util::now() - 600_000).abs() < 5_000);
    }

    #[test]
    fn bad_recurrences_say_what_is_wrong() {
        for bad in [
            json!({}),
            json!({"recurrence": {"type": "weekly"}}),
            json!({"recurrence": {"type": "every"}}),
            json!({"recurrence": {"type": "daily"}}),
            json!({"recurrence": {"type": "daily", "hour": 300}}),
            json!({"recurrence": {"type": "daily", "hour": 9, "weekdays": [7]}}),
            json!({"recurrence": {"type": "daily", "hour": 9, "weekdays": [-1]}}),
            json!({"recurrence": {"type": "once"}}),
            json!({"recurrence": {"type": "once", "at": "soon"}}),
            json!({"every_minutes": 5_000_000_000_u64}),
        ] {
            assert!(recurrence(&args(bad.clone())).is_err(), "{bad}");
        }
    }
}
