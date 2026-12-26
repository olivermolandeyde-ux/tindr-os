-- SPDX-License-Identifier: Apache-2.0
-- Run once as the postgres user.
CREATE ROLE zelqakonto LOGIN;
CREATE DATABASE zelqakonto OWNER zelqakonto;
REVOKE ALL ON DATABASE zelqakonto FROM PUBLIC;
