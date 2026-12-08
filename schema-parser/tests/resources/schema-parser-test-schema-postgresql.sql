create schema if not exists test;

create or replace function uuidv7() returns uuid language sql volatile parallel safe as $$
   -- The low 6 bytes (48 bits) of the UNIX timestamp in milliseconds replace the first 6 bytes of a random
   -- v4 uuid (which already carries the RFC 4122 variant); byte 6 gets the version nibble 0111 (UUID v7)
   select encode(
      set_byte(
         overlay(
            uuid_send(gen_random_uuid())
            placing substring(int8send(floor(extract(epoch from clock_timestamp()) * 1000)::bigint) from 3)
            from 1 for 6
         ),
         6,
         (get_byte(uuid_send(gen_random_uuid()), 6) & 15) | 112
      ),
      'hex'
   )::uuid;
$$;

create or replace function generate_uuid() returns uuid language sql volatile parallel safe as $$
   select uuidv7();
$$;

do $$
begin
   if (select usesuper from pg_user where usename = CURRENT_USER) then
      create extension if not exists "citext";
      create extension if not exists "btree_gist";
   else
      raise notice 'Could not create extensions, user % does not have permission.', current_user;
   end if;
end;
$$;

drop type if exists gender_type cascade;
create type gender_type as enum ('M','F');

drop type if exists show_in_module_type cascade;
create type show_in_module_type as enum ('A','B','L');

drop type if exists test_enum_type cascade;
create type test_enum_type as enum ('1','2');

other top sql for pgsql 1;

other top sql for pgsql 2;

/* public.Assignment */
drop table if exists public.Assignment cascade;

create table public.Assignment
(
   ID serial not null,
   PropertyID integer not null,
   ParentAssignmentID integer,
   Name text not null,
   constraint pk_assignment primary key (ID),
   constraint ak_assignment1 unique (ID,PropertyID)
);

/* public.ChildTable */
drop table if exists public.ChildTable cascade;

create table public.ChildTable
(
   ID serial not null,
   ParentID integer not null,
   Name text not null,
   constraint pk_childtable primary key (ID),
   constraint ak_childtable1 unique (ParentID,Name)
);

/* public.ColumnTesterTable */
drop table if exists public.ColumnTesterTable cascade;

create table public.ColumnTesterTable
(
   sequence serial not null,
   byte smallint,
   short smallint,
   int integer,
   long bigint,
   float real,
   double double precision,
   decimal decimal(19,4),
   boolean boolean,
   date date,
   datetime timestamp,
   time time,
   timestamp timestamp,
   char char(1) default 'A',
   varchar text,
   varcharWithCheck text,
   enum test_enum_type,
   text text,
   binary bytea,
   uuid uuid,
   json jsonb,
   constraint ck_columntes_int_B3963409 check(int >= 1 and int <= 500),
   constraint ck_columntes_varcharwi_353F3BCB check(varcharWithCheck = 'ABC123')
);

/* public.KBI */
drop table if exists public.KBI cascade;

create table public.KBI
(
   ID serial not null,
   PropertyID integer not null,
   Name text not null,
   Code text not null,
   ShowInModule show_in_module_type not null,
   MasterKBICodeID integer,
   UnitID integer,
   constraint pk_kbi primary key (ID),
   constraint ak_kbi1 unique (PropertyID,Name),
   constraint ak_kbi2 unique (PropertyID,Code)
);

create index ix_kbi1 on public.KBI (MasterKBICodeID);

/* public.LongSequenceTesterTable */
drop table if exists public.LongSequenceTesterTable cascade;

create table public.LongSequenceTesterTable
(
   longsequence bigserial not null
);

/* public.MasterKBICode */
drop table if exists public.MasterKBICode cascade;

create table public.MasterKBICode
(
   ID serial not null,
   Code text not null,
   Description text not null,
   ShowOnDashboard boolean not null,
   SortOrder integer,
   GroupingFreeForm text,
   constraint pk_masterkbicode primary key (ID),
   constraint ak_masterkbicode1 unique (Code)
);

/* public.ParentTable */
drop table if exists public.ParentTable cascade;

create table public.ParentTable
(
   ID serial not null,
   Name text not null,
   Extra text,
   Gender gender_type,
   constraint pk_parenttable primary key (ID),
   constraint ak_parenttable1 unique (Name,Extra)
);

create index ix_parenttable1 on public.ParentTable (Extra, Name);
create index ix_parenttable2 on public.ParentTable (ID, Name, Extra);

insert into ParentTable (Name,Extra,Gender) values ('AAA','Extra AAA','M');
insert into ParentTable (Name,Extra,Gender) values ('BBB','Extra BBB','F');
insert into ParentTable (Name,Extra,Gender) values ('PGSQL','Extra PGSQL','M');

/* public.Property */
drop table if exists public.Property cascade;

create table public.Property
(
   ID serial not null,
   Name text not null,
   ShortName text not null,
   Code text not null,
   AltCode text not null,
   NumberRooms smallint not null,
   RegionID integer,
   constraint pk_property primary key (ID),
   constraint ak_property1 unique (Name),
   constraint ak_property2 unique (Code),
   constraint ak_property3 unique (AltCode),
   constraint ck_property_numberroo_90DF89E5 check(NumberRooms >= 0 and NumberRooms <= 20000)
);

/* public.Region */
drop table if exists public.Region cascade;

create table public.Region
(
   ID serial not null,
   Name text not null,
   ShortName text not null,
   Code text not null,
   ExcludeFromCorpReports boolean not null,
   constraint pk_region primary key (ID),
   constraint ak_region1 unique (Name),
   constraint ak_region2 unique (Code)
);

/* test.Unit */
drop table if exists test.Unit cascade;

create table test.Unit
(
   ID serial not null,
   PropertyID integer not null,
   Name text not null,
   SingularName text not null,
   Symbol text not null,
   Comment text,
   constraint pk_unit primary key (ID),
   constraint ak_unit1 unique (PropertyID,Name),
   constraint ak_unit2 unique (PropertyID,SingularName)
);

/* relations */
alter table public.Assignment add constraint fk_assignment1 foreign key (PropertyID) references public.Property(ID) on delete cascade;
alter table public.Assignment add constraint fk_assignment2 foreign key (ParentAssignmentID, PropertyID) references public.Assignment(ID, PropertyID) on delete cascade;
alter table public.ChildTable add constraint fk_childtable1 foreign key (ParentID) references public.ParentTable(ID) on delete cascade;
alter table public.KBI add constraint fk_kbi1 foreign key (PropertyID) references public.Property(ID) on delete cascade;
alter table public.KBI add constraint fk_kbi2 foreign key (UnitID) references test.Unit(ID) on delete set null;
alter table public.KBI add constraint fk_kbi3 foreign key (MasterKBICodeID) references public.MasterKBICode(ID) on delete set null;
alter table public.Property add constraint fk_property1 foreign key (RegionID) references public.Region(ID) on delete set null;
alter table test.Unit add constraint fk_unit1 foreign key (PropertyID) references public.Property(ID) on delete cascade;

/* public.parenttable_delete */
create or replace function public.parenttable_delete() returns trigger as $BODY$
begin
   update public.ParentTableAggregation as dest set
      CountOfData = coalesce(dest.CountOfData, 0) - agg.CountOfData,
      SumOfData = coalesce(dest.SumOfData, 0) - agg.SumOfData,
      timestamp = now()
   from (select cast(Extra as date) as Extra, Source1 as Destination1, Source2 as Destination2, 1 as CountOfData, coalesce(Name, 0) as SumOfData from (select old.*) as src where (criteria)) as agg
   where dest.Destination1 = agg.Destination1 and dest.Destination2 = agg.Destination2 and dest.Extra = agg.Extra;
   update public.ParentTableAggregation2 as dest set
      CountOfData = coalesce(dest.CountOfData, 0) - agg.CountOfData,
      SumOfData = coalesce(dest.SumOfData, 0) - agg.SumOfData,
      timestamp = now()
   from (select cast(Extra as date) as Extra, Source1 as Destination1, Source2 as Destination2, 1 as CountOfData, coalesce(Name, 0) as SumOfData from (select old.*) as src) as agg
   where dest.Destination1 = agg.Destination1 and dest.Destination2 = agg.Destination2 and dest.Extra = agg.Extra;
delete from pgsql
   return null;
end;
$BODY$ language plpgsql;

drop trigger if exists parenttable_delete on public.ParentTable cascade;
create trigger parenttable_delete after delete on public.ParentTable
   for each row execute procedure public.parenttable_delete();

/* public.parenttable_update */
create or replace function public.parenttable_update() returns trigger as $BODY$
begin
   if tg_op = 'UPDATE' then
      update public.ParentTableAggregation as dest set
         CountOfData = coalesce(dest.CountOfData, 0) - agg.CountOfData,
         SumOfData = coalesce(dest.SumOfData, 0) - agg.SumOfData,
         timestamp = now()
      from (select cast(Extra as date) as Extra, Source1 as Destination1, Source2 as Destination2, 1 as CountOfData, coalesce(Name, 0) as SumOfData from (select old.*) as src where (criteria)) as agg
      where dest.Destination1 = agg.Destination1 and dest.Destination2 = agg.Destination2 and dest.Extra = agg.Extra;
   end if;
   insert into public.ParentTableAggregation as dest (timestamp, Extra, Destination1, Destination2, CountOfData, SumOfData)
   select now(), agg.Extra, agg.Destination1, agg.Destination2, agg.CountOfData, agg.SumOfData from (select cast(Extra as date) as Extra, Source1 as Destination1, Source2 as Destination2, 1 as CountOfData, coalesce(Name, 0) as SumOfData from (select new.*) as src where (criteria)) as agg where true
   on conflict (Destination1, Destination2, Extra) do update set
      CountOfData = coalesce(dest.CountOfData, 0) + excluded.CountOfData,
      SumOfData = coalesce(dest.SumOfData, 0) + excluded.SumOfData,
      timestamp = excluded.timestamp;
   if tg_op = 'INSERT' then
      insert into public.ParentTableAggregation2 as dest (timestamp, Extra, Destination1, Destination2, CountOfData, SumOfData)
      select now(), agg.Extra, agg.Destination1, agg.Destination2, agg.CountOfData, agg.SumOfData from (select cast(Extra as date) as Extra, Source1 as Destination1, Source2 as Destination2, 1 as CountOfData, coalesce(Name, 0) as SumOfData from (select new.*) as src) as agg where true
      on conflict (Destination1, Destination2, Extra) do update set
         CountOfData = coalesce(dest.CountOfData, 0) + excluded.CountOfData,
         SumOfData = coalesce(dest.SumOfData, 0) + excluded.SumOfData,
         timestamp = excluded.timestamp;
   elsif new.Name is distinct from old.Name
         or new.SourceDerivedFrom1 is distinct from old.SourceDerivedFrom1
         or new.SourceDerivedFrom2 is distinct from old.SourceDerivedFrom2
         or new.Extra is distinct from old.Extra then
      update public.ParentTableAggregation2 as dest set
         CountOfData = coalesce(dest.CountOfData, 0) - agg.CountOfData,
         SumOfData = coalesce(dest.SumOfData, 0) - agg.SumOfData,
         timestamp = now()
      from (select cast(Extra as date) as Extra, Source1 as Destination1, Source2 as Destination2, 1 as CountOfData, coalesce(Name, 0) as SumOfData from (select old.*) as src) as agg
      where dest.Destination1 = agg.Destination1 and dest.Destination2 = agg.Destination2 and dest.Extra = agg.Extra;
      insert into public.ParentTableAggregation2 as dest (timestamp, Extra, Destination1, Destination2, CountOfData, SumOfData)
      select now(), agg.Extra, agg.Destination1, agg.Destination2, agg.CountOfData, agg.SumOfData from (select cast(Extra as date) as Extra, Source1 as Destination1, Source2 as Destination2, 1 as CountOfData, coalesce(Name, 0) as SumOfData from (select new.*) as src) as agg where true
      on conflict (Destination1, Destination2, Extra) do update set
         CountOfData = coalesce(dest.CountOfData, 0) + excluded.CountOfData,
         SumOfData = coalesce(dest.SumOfData, 0) + excluded.SumOfData,
         timestamp = excluded.timestamp;
   end if;
update pgsql
   return new;
end;
$BODY$ language plpgsql;

drop trigger if exists parenttable_update on public.ParentTable cascade;
create trigger parenttable_update after insert or update on public.ParentTable
   for each row execute procedure public.parenttable_update();

sql-function-1;

sql-function-2;

custom function sql for pgsql 1;

custom function sql for pgsql 2;

/* public.TestView1 */
create or replace view public.TestView1 as
   select * from ParentTable;

/* public.TestView2 */
create or replace view public.TestView2 as
   select * from pgsql;

/* test.TestView1 */
create or replace view test.TestView1 as
   select * from ParentTable;

sql-procedure-1;

sql-procedure-2;

custom procedure sql for pgsql 1;

custom procedure sql for pgsql 2;

custom procedure sql for mssql 2;

other bottom sql for pgsql 1;

other bottom sql for pgsql 2;

