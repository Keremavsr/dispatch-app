-- Dispatch Mobile: run once in your Supabase project (SQL editor), then turn on
-- Authentication > Sign In / Providers > "Allow anonymous sign-ins".
-- Safe to run again: every statement is idempotent. Schema version: 1.
-- Nothing here stores chats or files: messages pass through Realtime end-to-end encrypted.
--
-- Push notifications (optional): create an APNs key in your Apple Developer account,
-- deploy it from desktop/electron/mobile with `supabase functions deploy dispatch-push --workdir desktop/electron/mobile`, and set
-- the secrets APNS_KEY, APNS_KEY_ID, APNS_TEAM_ID, APNS_BUNDLE_ID (`supabase secrets set ...`).
-- Without them the app works the same, only without notifications.

create table if not exists public.dispatch_machines (
  id uuid primary key default gen_random_uuid(),
  owner uuid not null default auth.uid() references auth.users(id) on delete cascade,
  name text not null default 'Dispatch',
  created_at timestamptz not null default now()
);

create table if not exists public.dispatch_devices (
  id uuid primary key default gen_random_uuid(),
  machine_id uuid not null references public.dispatch_machines(id) on delete cascade,
  user_id uuid references auth.users(id) on delete cascade,
  name text not null default 'Phone',
  code_hash text,
  expires_at timestamptz,
  paired_at timestamptz,
  created_at timestamptz not null default now()
);

create table if not exists public.dispatch_meta (key text primary key, value text not null);
insert into public.dispatch_meta (key, value) values ('schema', '1') on conflict (key) do update set value = excluded.value;

alter table public.dispatch_machines enable row level security;
alter table public.dispatch_devices enable row level security;
alter table public.dispatch_meta enable row level security;

drop policy if exists "owner manages machine" on public.dispatch_machines;
create policy "owner manages machine" on public.dispatch_machines for all to authenticated
  using (owner = auth.uid()) with check (owner = auth.uid());

-- The machine owner creates, lists and removes devices; a phone sees only its own row.
drop policy if exists "owner manages devices" on public.dispatch_devices;
create policy "owner manages devices" on public.dispatch_devices for all to authenticated
  using (exists (select 1 from public.dispatch_machines m where m.id = machine_id and m.owner = auth.uid()))
  with check (exists (select 1 from public.dispatch_machines m where m.id = machine_id and m.owner = auth.uid()));
drop policy if exists "phone reads own device" on public.dispatch_devices;
create policy "phone reads own device" on public.dispatch_devices for select to authenticated using (user_id = auth.uid());

drop policy if exists "anyone reads schema version" on public.dispatch_meta;
create policy "anyone reads schema version" on public.dispatch_meta for select to anon, authenticated using (true);

-- A phone claims a device with the one-time code from the QR. Codes expire after 10 minutes and work once.
create or replace function public.dispatch_claim_device(device uuid, code text, phone_name text default 'Phone')
returns json language plpgsql security definer set search_path = public, extensions as $$
declare d public.dispatch_devices; m public.dispatch_machines;
begin
  if auth.uid() is null then raise exception 'not signed in'; end if;
  update public.dispatch_devices set user_id = auth.uid(), code_hash = null, expires_at = null, paired_at = now(),
    name = left(coalesce(nullif(phone_name, ''), 'Phone'), 60)
  where id = device and user_id is null and code_hash is not null and expires_at > now()
    and code_hash = encode(extensions.digest(code, 'sha256'), 'hex')
  returning * into d;
  if d.id is null then raise exception 'pairing code is invalid or expired'; end if;
  select * into m from public.dispatch_machines where id = d.machine_id;
  return json_build_object('device', d.id, 'machine', m.id, 'name', m.name);
end $$;
revoke all on function public.dispatch_claim_device(uuid, text, text) from public, anon;
grant execute on function public.dispatch_claim_device(uuid, text, text) to authenticated;

-- Realtime: the private channel "dispatch:<device id>" is open only to that phone and its machine's owner.
-- A security definer check, so the phone need not see the machine row.
create or replace function public.dispatch_can_use(topic text) returns boolean
language sql stable security definer set search_path = public as $$
  select exists (select 1 from public.dispatch_devices d join public.dispatch_machines m on m.id = d.machine_id
    where 'dispatch:' || d.id::text = topic and (d.user_id = auth.uid() or m.owner = auth.uid()));
$$;
revoke all on function public.dispatch_can_use(text) from public, anon;
grant execute on function public.dispatch_can_use(text) to authenticated;

drop policy if exists "dispatch device channel read" on realtime.messages;
create policy "dispatch device channel read" on realtime.messages for select to authenticated using (
  realtime.messages.extension in ('broadcast', 'presence') and public.dispatch_can_use((select realtime.topic())));
drop policy if exists "dispatch device channel write" on realtime.messages;
create policy "dispatch device channel write" on realtime.messages for insert to authenticated with check (
  realtime.messages.extension in ('broadcast', 'presence') and public.dispatch_can_use((select realtime.topic())));
